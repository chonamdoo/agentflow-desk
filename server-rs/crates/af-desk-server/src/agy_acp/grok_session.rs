use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::TokenCells;
use af_desk_db::validation::truncate_utf8_chars;
use af_redact::redact_sensitive_text_untruncated;
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::Instant;

use super::{
    ACP_STOP_REASONS, AcpConnection, AcpFailure, AcpProcess, AcpTurnPlan, AcpTurnRequest,
    AgentCapabilities, CHILD_EXIT_GRACE, JSONRPC_METHOD_NOT_FOUND, MAX_ACP_ERROR_CHARS,
    MODEL_CONFIG_ID, PermissionDecision, SettledApproval, TurnInterrupt, TurnState, absolute_cwd,
    acp_initialize_params, baseline_permission, build_allowed_attachment_roots,
    build_verified_acp_prompt_blocks, child_home, collect_stderr, config_option_current_value,
    effective_model, extract_acp_tool_approval_fields, find_config_option, grok_ask_hook,
    is_interaction_tool_call, json_i64_field, mcp_capabilities, permission_reply,
    read_bounded_line, settle_waiting_approvals, spawn_acp_process, tail_chars,
    verify_protocol_version, wait_cancel,
};
use crate::chat_attachments::collect_attachment_parent_dirs;
use crate::cli_output::{classify_cli_turn_error, inactivity_timeout_duration};
use crate::cli_turn_types::{
    CliProgressSignal, CliTurnError, CliUsageSnapshot, ParsedCliOutput, ProviderCliOutput,
    TeamResults, ToolProfile, TurnPermissionPolicy, TurnReply, UsagePrecision, UsageReport,
    pgid_reap_grace_duration, turn_timeout_duration,
};
use crate::process_group::{DescendantGroups, reap_child_process_group};
use crate::providers::acp_todos::AcpTodoReader;
use crate::providers::acp_tool_calls::AcpToolCallReader;
use crate::providers::drivers::{
    CliProcessTracker, begin_cli_stop, clear_spawned_cli_process_if_gone,
    sandbox_exec_spawn_failure,
};
use crate::providers::live_progress::{
    NormalizedProgressEvent, NormalizedSubagentStats, SubagentMember, SubagentState,
};
use crate::providers::login_dirs::{LoginDirs, wrapped_binary};
use crate::providers::team_results::TeamResultLedger;
use crate::providers::{
    ExternalMcpHttpKind, ExternalMcpTransport, ProviderError, SupportedProvider,
};
use crate::tool_approvals::{ToolApprovalVerdict, check_tool_hard_deny};
use crate::turn_control_wire::{StopTaskCommand, StopTaskWireOutcome, SubagentControlReceiver};

const CANCEL_SUBAGENT: &str = "_x.ai/subagent/cancel";

const LABEL: &str = "Grok";
const EFFORT_CONFIG_ID: &str = "reasoning_effort";
const OPEN_TIMEOUT: Duration = Duration::from_secs(120);
const CANCEL_GRACE: Duration = Duration::from_secs(2);
const AGENT_MODE_ID: &str = "default";
const FOLLOW_UP_GRACE: Duration = Duration::from_secs(3);
const USAGE_TIMEOUT: Duration = Duration::from_secs(5);
const CHILD_GROUP_CHECK_INTERVAL: Duration = Duration::from_secs(5);
const MAX_TOOL_LABEL_CHARS: usize = 200;
const MAX_TEAMMATE_SUMMARY_CHARS: usize = 4_000;
const USED_UP_WORDS: [&str; 6] = [
    "usage_limit",
    "usage limit",
    "hit your limit",
    "weekly limit",
    "quota",
    "credits",
];

struct Opening<'a> {
    cwd: &'a str,
    system_prompt: Option<&'a str>,
    ask_hook_dir: Option<&'a str>,
}

pub(super) struct SessionRules<'a> {
    pub(super) system_prompt: Option<&'a str>,
    pub(super) asks_user: bool,
}

enum Stop {
    Agent(AcpFailure),
    Told(CliTurnError),
}

impl From<AcpFailure> for Stop {
    fn from(failure: AcpFailure) -> Self {
        Self::Agent(failure)
    }
}

enum Frame {
    Message(Value),
    Approval(SettledApproval),
    Silent,
}

struct Reply {
    id: u64,
    result: Result<Value, AcpFailure>,
}

struct Denial {
    by_user: bool,
    tool: String,
}

struct Teammate {
    session: String,
    parent: Option<String>,
    agent_type: Option<String>,
    description: Option<Arc<str>>,
    member: Box<SubagentMember>,
    spawn_call: Option<String>,
    stop_session: Option<String>,
}

#[derive(Default)]
struct LeaderTools {
    spawning: BTreeSet<String>,
    running: BTreeSet<String>,
}

impl LeaderTools {
    fn observe(&mut self, update: &Value) {
        if !is_tool_call(update) {
            return;
        }
        let Some(id) = text_field(update, "toolCallId") else {
            return;
        };
        match update.get("status").and_then(Value::as_str) {
            Some("completed" | "failed" | "cancelled") => {
                self.spawning.remove(&id);
                self.running.remove(&id);
                return;
            }
            Some("in_progress") => {
                self.running.insert(id.clone());
            }
            _ => {}
        }
        if starts_teammate(update) {
            self.spawning.insert(id);
        }
    }
}

#[derive(Default)]
struct Team {
    control: Option<SubagentControlReceiver>,
    pending_stops: BTreeMap<u64, StopTaskCommand>,
    tx: Option<UnboundedSender<NormalizedProgressEvent>>,
    open: BTreeMap<String, Teammate>,
    sessions: BTreeSet<String>,
    tools: LeaderTools,
    results: TeamResultLedger,
}

fn supports_cancel(error: &AcpFailure) -> bool {
    let AcpFailure::Rpc {
        code: -32602,
        message,
        data,
    } = error
    else {
        return false;
    };
    [
        Some(message.as_str()),
        data.as_ref().and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    .any(|text| {
        text.contains("missing field `subagentId`")
            || text
                .split_once("missing field subagentId")
                .is_some_and(|(_, rest)| rest.is_empty() || rest.starts_with([' ', ',', '.', ':']))
    })
}

fn cancel_outcome(message: &Value, target: &str) -> StopTaskWireOutcome {
    let result = &message["result"]["result"];
    if !message["error"].is_null() || result["subagentId"].as_str() != Some(target) {
        return StopTaskWireOutcome::Error;
    }
    match (
        result["outcome"]["kind"].as_str(),
        result["cancelled"].as_bool(),
    ) {
        (Some("cancelled"), Some(true)) => StopTaskWireOutcome::Success,
        (Some("already_finished"), Some(false)) => StopTaskWireOutcome::AlreadyFinished,
        (Some("not_found"), Some(false)) => StopTaskWireOutcome::NotFound,
        _ => StopTaskWireOutcome::Error,
    }
}

impl Team {
    async fn next_stop(&mut self) -> Option<StopTaskCommand> {
        match self.control.as_mut() {
            Some(control) => control.cmd_rx.recv().await,
            None => std::future::pending().await,
        }
    }

    fn spawn_call(&self) -> Option<String> {
        let taken = |id: &&String| {
            self.open
                .values()
                .any(|mate| mate.spawn_call.as_ref() == Some(*id))
        };
        self.tools.spawning.iter().find(|id| !taken(id)).cloned()
    }

    fn knows(&self, lead: Option<&str>, session: &str) -> bool {
        lead == Some(session) || self.open.values().any(|mate| mate.session == session)
    }

    fn observe(&mut self, lead: Option<&str>, message: &Value) {
        if message.get("method").and_then(Value::as_str) != Some("_x.ai/session_notification") {
            return;
        }
        let Some(update) = message.pointer("/params/update") else {
            return;
        };
        let Some(child_id) = text_field(update, "subagent_id") else {
            return;
        };
        let parent = text_field(update, "parent_session_id");
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("subagent_spawned") => {
                if self.open.contains_key(&child_id)
                    || !parent.as_deref().is_some_and(|id| self.knows(lead, id))
                {
                    return;
                }
                let works_for_lead = parent.as_deref() == lead;
                let session =
                    text_field(update, "child_session_id").unwrap_or_else(|| child_id.clone());
                let stop_session = lead
                    .filter(|id| {
                        self.control.is_some()
                            && update["parent_session_id"].as_str() == Some(*id)
                            && message["params"]["sessionId"].as_str() == Some(*id)
                            && update["subagent_id"].as_str() == Some(child_id.as_str())
                            && child_id != *id
                            && session != *id
                            && !self.sessions.contains(&session)
                    })
                    .map(str::to_owned);
                let mate = Teammate {
                    session,
                    stop_session,
                    parent: parent.filter(|_| !works_for_lead),
                    agent_type: text_field(update, "subagent_type"),
                    description: text_field(update, "description").map(Arc::from),
                    member: Box::new(SubagentMember {
                        model: text_field(update, "model"),
                        lead: lead.map(str::to_string),
                        record_id: None,
                        record: None,
                        usage: crate::providers::team_usage::MemberUsage::Unread,
                    }),
                    spawn_call: works_for_lead.then(|| self.spawn_call()).flatten(),
                };
                if works_for_lead {
                    self.results.started(&child_id);
                }
                self.send(&child_id, &mate, SubagentState::Working, None, None);
                self.sessions.insert(mate.session.clone());
                self.open.insert(child_id, mate);
            }
            Some("subagent_finished") => {
                let parent = parent.or_else(|| text_field(&message["params"], "sessionId"));
                if !parent.as_deref().is_some_and(|id| self.knows(lead, id)) {
                    return;
                }
                let Some(mate) = self.open.remove(&child_id) else {
                    return;
                };
                let status = match update.get("status").and_then(Value::as_str) {
                    Some("completed") => SubagentState::Completed,
                    Some("cancelled") => SubagentState::Cancelled,
                    _ => SubagentState::Failed,
                };
                let waiting_tool = mate
                    .spawn_call
                    .as_ref()
                    .is_some_and(|id| self.tools.spawning.contains(id));
                match status {
                    SubagentState::Cancelled => self.results.stopped(&child_id),
                    _ if waiting_tool => self.results.settled(&child_id),
                    _ => self.results.finished(&child_id),
                }
                let summary = text_field(update, "error")
                    .or_else(|| text_field(update, "output"))
                    .map(|text| redact_sensitive_text_untruncated(&text))
                    .map(|text| Arc::from(truncate_utf8_chars(&text, MAX_TEAMMATE_SUMMARY_CHARS)));
                let count = |key: &str| update.get(key).and_then(Value::as_u64);
                let stats = NormalizedSubagentStats {
                    total_tokens: count("tokens_used").filter(|tokens| *tokens > 0),
                    tool_uses: count("tool_calls"),
                    duration_ms: count("duration_ms"),
                };
                self.send(&child_id, &mate, status, summary, Some(stats));
            }
            _ => {}
        }
    }

    fn cancel_open(&mut self) {
        for (child_id, mate) in std::mem::take(&mut self.open) {
            self.send(&child_id, &mate, SubagentState::Cancelled, None, None);
        }
    }

    fn send(
        &self,
        child_id: &str,
        mate: &Teammate,
        status: SubagentState,
        summary: Option<Arc<str>>,
        stats: Option<NormalizedSubagentStats>,
    ) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(NormalizedProgressEvent::Subagent {
                child_id: child_id.to_string(),
                parent_child_id: mate.parent.clone(),
                status,
                child_started: true,
                agent_type: mate.agent_type.clone(),
                description: mate.description.clone(),
                summary,
                stats: stats.filter(|stats| !stats.is_empty()),
                stop_task_id: (mate.stop_session.is_some() && status == SubagentState::Working)
                    .then(|| child_id.to_owned()),
                member: mate.member.clone(),
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FirstAnswer {
    Open(Option<String>),
    RepliedUnnamed,
    Closed(Option<String>),
}

impl Default for FirstAnswer {
    fn default() -> Self {
        Self::Open(None)
    }
}

impl FirstAnswer {
    fn is(&self, id: &str) -> bool {
        match self {
            Self::Open(first) | Self::Closed(first) => first.as_deref() == Some(id),
            Self::RepliedUnnamed => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    First,
    FollowUp,
    Repeated,
}

#[derive(Default)]
struct Answers {
    queued: Option<String>,
    running: Option<String>,
    first: FirstAnswer,
    seen: BTreeSet<String>,
    latest: Option<String>,
    ended: Vec<(String, Option<String>)>,
}

impl Answers {
    fn has_ended(&self, id: &str) -> bool {
        self.ended.iter().any(|(ended, _)| ended == id)
    }

    fn sees(&mut self, id: &str) -> bool {
        if self.has_ended(id) {
            return false;
        }
        if self.first == FirstAnswer::Open(None) {
            self.first = FirstAnswer::Open(Some(id.to_string()));
        }
        self.seen.insert(id.to_string());
        let is_new = self.latest.as_deref().is_some_and(|latest| latest != id);
        self.latest = Some(id.to_string());
        is_new
    }

    fn ends(&mut self, id: &str, stop_reason: Option<String>) -> bool {
        if self.queued.as_deref() == Some(id) {
            self.queued = None;
        }
        if self.running.as_deref() == Some(id) {
            self.running = None;
        }
        if self.has_ended(id) {
            return false;
        }
        self.ended.push((id.to_string(), stop_reason));
        self.latest.as_deref().is_none_or(|latest| latest == id)
    }

    fn completes(&mut self, id: Option<&str>) -> Ending {
        if id.is_some_and(|id| self.has_ended(id)) {
            return Ending::Repeated;
        }
        let first = match (&self.first, id) {
            (FirstAnswer::Closed(_), _) => return Ending::FollowUp,
            (FirstAnswer::Open(Some(first)), Some(id)) if first != id => return Ending::FollowUp,
            (FirstAnswer::RepliedUnnamed, Some(id)) if self.seen.contains(id) => {
                return Ending::FollowUp;
            }
            (FirstAnswer::Open(Some(first)), _) => Some(first.clone()),
            (FirstAnswer::Open(None) | FirstAnswer::RepliedUnnamed, id) => id.map(str::to_string),
        };
        self.first = FirstAnswer::Closed(first);
        Ending::First
    }

    fn replied(&mut self, named: Option<String>) -> Option<String> {
        let id = named.or_else(|| match &self.first {
            FirstAnswer::Open(first) | FirstAnswer::Closed(first) => first.clone(),
            FirstAnswer::RepliedUnnamed => None,
        });
        self.first = match (&id, &self.first) {
            (None, FirstAnswer::Open(_) | FirstAnswer::RepliedUnnamed) => {
                FirstAnswer::RepliedUnnamed
            }
            _ => FirstAnswer::Closed(id.clone()),
        };
        id
    }

    fn is_busy(&self) -> bool {
        self.queued.is_some() || self.running.is_some()
    }

    fn last_follow_up_stop(&self) -> Option<&str> {
        self.ended
            .iter()
            .rev()
            .find(|(id, _)| !self.first.is(id))
            .and_then(|(_, stop_reason)| stop_reason.as_deref())
    }
}

#[derive(Default)]
struct UsageEstimate {
    leader_context: i64,
    answered: BTreeSet<String>,
    later_answers: i64,
}

impl UsageEstimate {
    fn saw_context(&mut self, tokens: i64) {
        self.leader_context = self.leader_context.max(tokens);
    }

    fn saw_answer(&mut self, session: String) {
        if !self.answered.insert(session) {
            self.later_answers += 1;
        }
    }

    fn cells(&self) -> TokenCells {
        let first_answers = i64::try_from(self.answered.len()).unwrap_or(i64::MAX);
        TokenCells {
            input_tokens: self.leader_context.saturating_mul(first_answers),
            cache_read_tokens: self.leader_context.saturating_mul(self.later_answers),
            ..TokenCells::default()
        }
    }
}

struct GrokTurn<F> {
    state: TurnState<F>,
    team: Team,
    asks_user: bool,
    denied: Vec<Denial>,
    said: Vec<String>,
    running_prompt: Option<u64>,
    answers: Answers,
    usage_is_partial: bool,
    usage_precision: UsagePrecision,
    estimate: UsageEstimate,
}

impl<F: FnMut(CliProgressSignal)> GrokTurn<F> {
    fn new(state: TurnState<F>, team: Team, asks_user: bool) -> Self {
        Self {
            state,
            team,
            asks_user,
            denied: Vec::new(),
            said: Vec::new(),
            running_prompt: None,
            answers: Answers::default(),
            usage_is_partial: false,
            usage_precision: UsagePrecision::Exact,
            estimate: UsageEstimate::default(),
        }
    }

    fn observe_estimate(&mut self, method: &str, about_lead: bool, params: &Value) {
        let before = self.estimate.cells();
        if method == "_x.ai/session_notification"
            && params
                .pointer("/update/sessionUpdate")
                .and_then(Value::as_str)
                == Some("response_completed")
            && let Some(session) = text_field(params, "sessionId")
        {
            self.estimate.saw_answer(session);
        } else if method == "session/update"
            && about_lead
            && let Some(context) = params.pointer("/_meta/totalTokens").and_then(Value::as_i64)
        {
            self.estimate.saw_context(context);
        }
        if self.estimate.cells() != before
            && let Some(so_far) = self.unconfirmed_usage()
        {
            *self
                .state
                .sink
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(so_far);
        }
    }

    fn unconfirmed_usage(&self) -> Option<CliUsageSnapshot> {
        let estimate = self.estimate.cells();
        let mut so_far = self.state.usage.clone();
        if estimate.total() > so_far.cells().total() {
            so_far.set_cells(estimate);
        }
        so_far.precision = UsagePrecision::Approximate;
        so_far.report = UsageReport::SoFar;
        (so_far.has_usage() || so_far.compact_boundary_seen()).then_some(so_far)
    }

    fn take_answer(&mut self) {
        let state = &mut self.state;
        if state.text_has_content {
            self.said.push(state.answer_text().trim().to_string());
        }
        state.text_bytes.clear();
        state.text_truncated = false;
        state.text_has_content = false;
        state.reset_post_tool_text_segment();
        state.saw_tool_activity = false;
    }

    fn answer_ended(&mut self, id: Option<String>, stop_reason: Option<String>) {
        let takes_text = match id {
            Some(id) => self.answers.ends(&id, stop_reason),
            None => true,
        };
        if takes_text {
            self.take_answer();
        }
    }

    fn follow_up_ended(&mut self, id: Option<&str>, stop_reason: Option<&str>) {
        if self.answers.completes(id) == Ending::FollowUp && stop_reason == Some("end_turn") {
            self.team.results.follow_up_answered();
        }
    }

    fn answer_seen(&mut self, id: &str) -> bool {
        if self.answers.sees(id) {
            self.take_answer();
        }
        !self.answers.has_ended(id)
    }

    fn observe(&mut self, method: &str, message: &Value) {
        let params = message.get("params").unwrap_or(&Value::Null);
        let about_lead = self.state.matches_active_session(params);
        let update = params.get("update").unwrap_or(&Value::Null);
        if self.state.capture_updates {
            self.team.observe(self.state.session_id.as_deref(), message);
            self.observe_estimate(method, about_lead, params);
        }
        if !about_lead {
            self.observe_teammate_tool(method, params, update);
            return;
        }
        match method {
            "session/update" => {
                if self.state.capture_updates
                    && let Some(prompt_id) = params
                        .get("_meta")
                        .and_then(|meta| text_field(meta, "promptId"))
                    && self.answer_seen(&prompt_id)
                {
                    self.answers.running = Some(prompt_id);
                }
                if self.state.capture_updates {
                    self.team.tools.observe(update);
                }
                if starts_teammate(update)
                    && let Some(calls) = &mut self.state.tool_call_reader
                {
                    calls.observe(update, true);
                }
                self.state
                    .handle_notification_with_history_state(method, params, false);
            }
            "_x.ai/session_notification"
                if self.state.capture_updates
                    && matches!(
                        update.get("sessionUpdate").and_then(Value::as_str),
                        Some("auto_compact_completed" | "compaction_recorded")
                    ) =>
            {
                self.state.usage.cache_metrics_mut().compact_boundary_seen = true;
                self.state.publish_usage();
            }
            "_x.ai/session_notification"
                if self.state.capture_updates
                    && update.get("sessionUpdate").and_then(Value::as_str)
                        == Some("turn_completed") =>
            {
                let id = text_field(update, "prompt_id").or_else(|| self.answers.running.clone());
                let stop_reason = text_field(update, "stop_reason");
                self.follow_up_ended(id.as_deref(), stop_reason.as_deref());
                self.answer_ended(id, stop_reason);
            }
            "_x.ai/queue/changed" if self.state.capture_updates => {
                self.answers.queued =
                    text_field(params, "runningPromptId").filter(|id| self.answer_seen(id));
            }
            _ => {}
        }
    }

    fn observe_teammate_tool(&mut self, method: &str, params: &Value, update: &Value) {
        let from_teammate =
            text_field(params, "sessionId").is_some_and(|id| self.team.sessions.contains(&id));
        if method != "session/update" || !from_teammate || !is_tool_call(update) {
            return;
        }
        self.state.close_approval_the_cli_gave_up(update);
        if let Some(files) = &self.state.file_sink {
            files.lock().expect("file evidence").acp(update);
        }
    }

    fn comes_from_team(&self, params: &Value) -> bool {
        let lead = self.state.session_id.as_deref();
        let requester = params.pointer("/toolCall/_meta/x.ai~1requestingSessionId");
        [
            params.get("sessionId"),
            requester.or(params.get("sessionId")),
        ]
        .into_iter()
        .all(|id| {
            id.and_then(Value::as_str)
                .is_some_and(|id| self.team.knows(lead, id))
        })
    }

    fn question_permission(&self, params: &Value) -> bool {
        use crate::providers::question_mcp::{TOOL, question_input};
        let Some(mcp) = self.state.active_question_mcp() else {
            return false;
        };
        let call = &params["toolCall"];
        let meta = &call["_meta"];
        if !self.state.matches_active_session(params)
            || meta
                .get("x.ai/requestingSessionId")
                .is_some_and(|id| id != &params["sessionId"])
            || params.pointer("/_meta/subagentInput").is_some()
            || meta.get("subagentInput").is_some()
            || call["kind"] != "other"
            || call
                .get("locations")
                .is_some_and(|locations| !locations.as_array().is_some_and(Vec::is_empty))
            || question_input(&call["rawInput"]).is_none()
        {
            return false;
        }
        if meta.get("mcp").is_some() || meta.get("is_mcp_tool_call").is_some() {
            return self.state.is_question_mcp_permission(params);
        }
        let expected = format!("{}__{TOOL}", mcp.server_name);
        call.get("name").unwrap_or(&call["title"]).as_str() == Some(expected.as_str())
    }

    fn room_permission(&self, params: &Value) -> Option<PermissionDecision> {
        let routing = self.state.routing.as_ref()?;
        let call = &params["toolCall"];
        let meta = &call["_meta"];
        let server = routing.server_entry["name"].as_str()?;
        let name = call
            .get("name")
            .unwrap_or(&call["title"])
            .as_str()
            .unwrap_or_default();
        let tool = if meta.get("mcp").is_some() || meta.get("is_mcp_tool_call").is_some() {
            if meta["is_mcp_tool_call"] != true || meta["mcp"]["server"] != server {
                return Some(PermissionDecision::reject(params));
            }
            meta["mcp"]["tool"].as_str()
        } else if let Some(tool) = name
            .strip_prefix(server)
            .and_then(|rest| rest.strip_prefix("__"))
        {
            Some(tool)
        } else if call["kind"] == "other" && name.contains("__") {
            return Some(PermissionDecision::reject(params));
        } else {
            return None;
        };
        let allowed = tool.is_some_and(|tool| {
            (routing.control_tools.contains(&tool)
                || (self.state.tool_profile == ToolProfile::ReadOnlyExplorer
                    && routing.lookup_tools.contains(&tool)))
                && routing.gate.valid_room_input(tool, &call["rawInput"])
        });
        Some(
            if allowed
                && self.state.matches_active_session(params)
                && meta
                    .get("x.ai/requestingSessionId")
                    .is_none_or(|id| id == &params["sessionId"])
                && call["kind"] == "other"
                && call
                    .get("name")
                    .zip(call.get("title"))
                    .is_none_or(|(name, title)| name == title)
                && call
                    .get("locations")
                    .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
            {
                PermissionDecision::allow_once(params)
            } else {
                PermissionDecision::reject(params)
            },
        )
    }

    fn judge_permission(&mut self, request_id: &Value, params: &Value) -> Option<Value> {
        self.state.record_evidence(|evidence| {
            evidence.permission_requests = evidence.permission_requests.saturating_add(1);
        });
        let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
        let tool = tool_label(tool_call);
        let policy = self.state.permission_policy;
        let writes = self.state.tool_profile == ToolProfile::WriteWorker;
        let kind = tool_call.get("kind").and_then(Value::as_str);
        let no_tools = self.state.tool_profile == ToolProfile::NoTools
            || policy == TurnPermissionPolicy::UnattendedReject;
        let refused = no_tools
            || (self.state.routing.is_some()
                && (self.state.hard_denied(request_id, params)
                    || super::extract_acp_security_warning(params).is_some()
                    || starts_teammate(tool_call)
                    || params.pointer("/_meta/subagentInput").is_some()
                    || tool_call.pointer("/_meta/subagentInput").is_some()))
            || !self.state.capture_updates
            || !self.comes_from_team(params)
            || self.state.touches_closed_login_dir(params)
            || super::empty_plan_permission(tool_call)
            || is_interaction_tool_call(tool_call)
            || text_field(tool_call, "toolCallId").is_none();
        let baseline = if refused {
            PermissionDecision::reject(params)
        } else if let Some(decision) = self.room_permission(params) {
            decision
        } else if self.asks_user
            && writes
            && !matches!(
                policy,
                TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::BotWorkspaceWrite
            )
            && let Some(approval) = &self.state.tool_approval
        {
            let (_, tool_name, _, tool_input) =
                extract_acp_tool_approval_fields(request_id, tool_call);
            if check_tool_hard_deny(&tool_name, &tool_input, approval.cwd.as_deref()).is_some() {
                PermissionDecision::reject(params)
            } else if self.question_permission(params) {
                PermissionDecision::allow_once(params)
            } else if policy == TurnPermissionPolicy::WorkspaceAutoEdit
                && kind == Some("edit")
                && let allowed @ PermissionDecision::Allow(_) =
                    self.server_decision(TurnPermissionPolicy::BotWorkspaceWrite, params)
            {
                allowed
            } else {
                PermissionDecision::AskUser
            }
        } else if writes && policy == TurnPermissionPolicy::FullBypass {
            PermissionDecision::allow_once(params)
        } else if writes
            && matches!(
                policy,
                TurnPermissionPolicy::Supervised | TurnPermissionPolicy::WorkspaceAutoEdit
            )
        {
            PermissionDecision::reject(params)
        } else {
            self.server_decision(policy, params)
        };
        match self.state.resolve_permission(request_id, params, baseline) {
            PermissionDecision::AskUser => None,
            PermissionDecision::Allow(outcome) => Some(outcome),
            PermissionDecision::Deny(outcome) => {
                self.denied.push(Denial {
                    by_user: false,
                    tool,
                });
                Some(outcome)
            }
        }
    }

    fn server_decision(&self, policy: TurnPermissionPolicy, params: &Value) -> PermissionDecision {
        baseline_permission(
            self.state.tool_profile,
            policy,
            params,
            self.state.cwd.as_deref(),
            &self.state.readable_dirs,
            false,
            false,
        )
    }

    fn settle_approval(&mut self, settled: &SettledApproval) -> Value {
        let params = &settled.params;
        self.state.stop_waiting_for(&settled.request_id);
        let mut tool = tool_label(params.get("toolCall").unwrap_or(&Value::Null));
        let mut by_user = false;
        match &settled.verdict {
            ToolApprovalVerdict::Allow => match PermissionDecision::allow_once(params) {
                PermissionDecision::Allow(outcome) => return outcome,
                PermissionDecision::Deny(outcome) => {
                    self.denied.push(Denial { by_user, tool });
                    return outcome;
                }
                PermissionDecision::AskUser => {}
            },
            ToolApprovalVerdict::Cancelled => return json!({ "outcome": "cancelled" }),
            ToolApprovalVerdict::DeniedByUser { .. } => by_user = true,
            ToolApprovalVerdict::Deny { message } => tool = format!("{tool} ({message})"),
        }
        self.denied.push(Denial { by_user, tool });
        super::reject_outcome(params)
    }

    fn absorb_usage(&mut self, usage: Option<&Value>) {
        let Some(usage) = usage else {
            return;
        };
        let count = |key: &str| json_i64_field(usage, key);
        let [input, output, cache_read, cache_write, reasoning] = [
            "inputTokens",
            "outputTokens",
            "cachedReadTokens",
            "cacheCreationTokens",
            "reasoningTokens",
        ]
        .map(count);
        let is_partial = usage.get("usageIsIncomplete").and_then(Value::as_bool) == Some(true);
        let known = &mut self.state.usage;
        let seen = known.input_tokens + known.cache_read_tokens + known.output_tokens;
        if input + output <= 0 || input + output < seen {
            self.usage_is_partial |= is_partial && seen == 0;
            return;
        }
        self.usage_is_partial = is_partial;
        known.input_tokens = input.saturating_sub(cache_read);
        known.output_tokens = output;
        known.cache_read_tokens = cache_read;
        known.cache_write_tokens = cache_write;
        known.reasoning_tokens = reasoning;
        known.usage_observed = true;
        known.report = if is_partial {
            UsageReport::SoFar
        } else {
            UsageReport::Final
        };
        let calls = count("modelCalls");
        if calls > 0 {
            known.cache_metrics_mut().api_request_count = Some(calls);
        }
        let snapshot = self.state.usage.clone();
        self.state
            .record_evidence(|evidence| evidence.absorb_usage(&snapshot));
        self.state.publish_usage();
    }

    fn report_partial_usage(&mut self) {
        if self.usage_is_partial {
            self.state.record_diagnostic(format!(
                "{LABEL}이 중단 전까지의 사용량만 알려 줘서 실제보다 적을 수 있습니다"
            ));
        }
    }

    fn absorb_result(&mut self, result: &Value) {
        if let Some(model) = result.pointer("/_meta/modelId").and_then(Value::as_str) {
            self.state.usage.model = Some(model.to_string());
        }
        self.absorb_usage(
            result
                .pointer("/_meta/usage")
                .or_else(|| result.get("usage")),
        );
        let context = result
            .pointer("/_meta/totalTokens")
            .and_then(Value::as_i64)
            .filter(|tokens| *tokens > 0);
        if context.is_some() && self.state.usage.usage_observed {
            self.state.usage.cache_metrics_mut().last_context_tokens = context;
            self.state.publish_usage();
        }
    }

    async fn keep_answer(&mut self, tracker: Option<&CliProcessTracker>) {
        self.take_answer();
        if let Some(tracker) = tracker
            && !self.said.is_empty()
        {
            tracker.keep_unfinished_answer(self.said.join("\n\n")).await;
        }
    }

    fn attach_unconfirmed_usage(&self, mut error: CliTurnError) -> CliTurnError {
        error.usage = self.unconfirmed_usage().map(Box::new);
        error
    }

    fn finish(mut self, stop_reason: &str) -> Result<ProviderCliOutput, CliTurnError> {
        self.take_answer();
        let denied_by_user = self.denied.iter().any(|denial| denial.by_user);
        let denied_tools = self
            .denied
            .iter()
            .map(|denial| denial.tool.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let answered = !self.said.is_empty();
        let usage = match self.usage_precision {
            UsagePrecision::Exact
                if !self.usage_is_partial && (stop_reason != "cancelled" || denied_by_user) =>
            {
                self.state.usage_snapshot()
            }
            _ => self.unconfirmed_usage(),
        };
        let error = match stop_reason {
            "end_turn" | "cancelled"
                if self.state.permission_policy == TurnPermissionPolicy::UnattendedReject
                    && !self.denied.is_empty() =>
            {
                Some((
                    "tool_denied",
                    format!("이 대화의 권한으로 쓸 수 없는 도구라 멈췄습니다: {denied_tools}"),
                ))
            }
            "end_turn" if self.denied.is_empty() || answered => None,
            "cancelled" if denied_by_user && answered => None,
            "end_turn" | "cancelled" if denied_by_user => Some((
                "tool_denied",
                format!("명령이 거절되어 멈췄어요. {denied_tools}"),
            )),
            "end_turn" | "cancelled" if !self.denied.is_empty() => Some((
                "tool_denied",
                format!("이 대화의 권한으로 쓸 수 없는 도구라 멈췄습니다: {denied_tools}"),
            )),
            "cancelled" => Some(("cancelled", format!("{LABEL} 응답이 취소되었습니다."))),
            "refusal" => Some((
                "refusal",
                format!("{LABEL}이 이번 요청에 대한 응답을 거절했습니다."),
            )),
            "max_tokens" => Some((
                "cli_failed",
                format!("{LABEL} 답변이 길이 한도에 닿아 중간에 끊겼습니다."),
            )),
            _ => Some((
                "cli_failed",
                format!("{LABEL}이 작업 횟수 한도에 닿아 끝내지 못했습니다."),
            )),
        };
        if let Some((code, message)) = error {
            let mut error = CliTurnError::new(code, message);
            error.usage = usage.map(Box::new);
            return Err(error);
        }
        if denied_by_user {
            self.said
                .push(format!("도구 사용이 거부되어 멈췄습니다: {denied_tools}"));
        } else if !self.denied.is_empty() {
            self.said.push(format!(
                "이 대화의 권한으로 쓸 수 없어 실행하지 않은 도구: {denied_tools}"
            ));
        }
        let text = self.said.join("\n\n");
        let team_results = if !self.team.results.has_missing() {
            TeamResults::Collected
        } else if self.usage_is_partial {
            TeamResults::Missing(UsagePrecision::Approximate)
        } else {
            TeamResults::Missing(self.usage_precision)
        };
        Ok(ProviderCliOutput {
            reply: TurnReply::blank_when(text.is_empty()),
            usage,
            parsed: ParsedCliOutput {
                text,
                resume_token: self.state.session_id,
                tool_events: self.state.tool_events,
            },
            routing_call: self
                .state
                .routing
                .and_then(|routing| routing.decision)
                .map(Box::new),
            observed_account_identity: None,
            team_results,
        })
    }
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn show_teammate_input(params: &mut Value) {
    let Some(input) = params.pointer("/_meta/subagentInput").cloned() else {
        return;
    };
    if let Some(tool_call) = params
        .pointer_mut("/toolCall")
        .and_then(Value::as_object_mut)
    {
        tool_call.entry("rawInput").or_insert(input);
    }
}

fn is_tool_call(update: &Value) -> bool {
    matches!(
        update.get("sessionUpdate").and_then(Value::as_str),
        Some("tool_call" | "tool_call_update")
    )
}

fn starts_teammate(update: &Value) -> bool {
    update.get("title").and_then(Value::as_str) == Some("spawn_subagent")
}

fn tool_label(tool_call: &Value) -> String {
    let named = text_field(tool_call, "title")
        .or_else(|| text_field(tool_call, "kind"))
        .unwrap_or_else(|| "이름 없는 도구".to_string());
    let redacted = redact_sensitive_text_untruncated(&named);
    truncate_utf8_chars(&redacted, MAX_TOOL_LABEL_CHARS).to_string()
}

async fn next_frame<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    wait: Duration,
) -> Result<Frame, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let deadline = Instant::now() + wait;
    loop {
        let line = tokio::select! {
            biased;
            Some(cmd) = turn.team.next_stop() => {
                let Some(lead) = turn.team.open.get(&cmd.task_id).and_then(|mate| mate.stop_session.as_deref()) else {
                    let _ = cmd.reply_tx.send(StopTaskWireOutcome::NotFound);
                    continue;
                };
                if cmd.reply_tx.is_closed() {
                    continue;
                }
                let params = json!({"sessionId": lead, "subagentId": cmd.task_id});
                let Ok(id) = conn.send_request(CANCEL_SUBAGENT, params).await else {
                    turn.team.control = None;
                    let _ = cmd.reply_tx.send(StopTaskWireOutcome::Disconnected);
                    continue;
                };
                turn.team.pending_stops.retain(|_, pending| !pending.reply_tx.is_closed());
                turn.team.pending_stops.insert(id, cmd);
                continue;
            }
            line = read_bounded_line(
                &mut conn.reader,
                &mut conn.partial,
                &mut conn.partial_started_during_history_load,
                false,
            ) => line.inspect_err(|_| turn.state.mark_incomplete_file_stream())?,
            Some(settled) = turn.state.waiting_approvals.next() => {
                return Ok(Frame::Approval(settled));
            }
            _ = conn.heartbeat.tick() => {
                turn.state.emit_heartbeat();
                continue;
            }
            _ = tokio::time::sleep_until(deadline), if turn.state.waiting_approvals.is_empty() => {
                return Ok(Frame::Silent);
            }
        };
        let Some(line) = line else {
            return Err(AcpFailure::Exited);
        };
        match serde_json::from_slice(&line.bytes) {
            Ok(message) => return Ok(Frame::Message(message)),
            Err(_) if line.bytes.trim_ascii().is_empty() => {}
            Err(_) => turn.state.mark_incomplete_file_stream(),
        }
    }
}

async fn handle<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    message: &Value,
) -> Result<Option<Reply>, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let request_id = message.get("id").filter(|id| !id.is_null());
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        let Some(id) = request_id.and_then(Value::as_u64) else {
            return Ok(None);
        };
        if let Some(cmd) = turn.team.pending_stops.remove(&id) {
            let _ = cmd.reply_tx.send(cancel_outcome(message, &cmd.task_id));
            return Ok(None);
        }
        let result = match message.get("error").filter(|error| !error.is_null()) {
            Some(error) => Err(AcpFailure::from_rpc_error(error)),
            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
        };
        return Ok(Some(Reply { id, result }));
    };
    let Some(request_id) = request_id else {
        turn.observe(method, message);
        return Ok(None);
    };
    if method != "session/request_permission" {
        let refused = json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "error": {
                "code": JSONRPC_METHOD_NOT_FOUND,
                "message": format!("Method not found: {method}"),
            },
        });
        conn.write_line(&refused.to_string()).await?;
        return Ok(None);
    }
    if turn.state.is_known_permission(request_id) {
        return Ok(None);
    }
    turn.state.record_pending_permission(request_id);
    let mut params = message.get("params").cloned().unwrap_or(Value::Null);
    grok_ask_hook::hide_note(&mut params);
    show_teammate_input(&mut params);
    if let Some(outcome) = turn.judge_permission(request_id, &params) {
        send_permission(conn, turn, request_id, &outcome).await?;
    }
    Ok(None)
}

async fn send_permission<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    request_id: &Value,
    outcome: &Value,
) -> Result<(), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let reply = permission_reply(request_id, outcome);
    conn.write_permission_reply(&mut turn.state, request_id, &reply)
        .await
}

async fn await_reply<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    id: u64,
) -> Result<Value, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    loop {
        match next_frame(conn, turn, inactivity_timeout_duration()).await? {
            Frame::Silent => return Err(silent_too_long()),
            Frame::Approval(settled) => {
                let outcome = turn.settle_approval(&settled);
                send_permission(conn, turn, &settled.request_id, &outcome).await?;
            }
            Frame::Message(message) => {
                if let Some(reply) = handle(conn, turn, &message).await?
                    && reply.id == id
                {
                    return reply.result;
                }
            }
        }
    }
}

async fn request<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    method: &str,
    params: Value,
) -> Result<Value, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let id = conn.send_request(method, params).await?;
    await_reply(conn, turn, id).await
}

fn resume_failure(failure: AcpFailure, resume_id: &str) -> Stop {
    let AcpFailure::Rpc { message, data, .. } = &failure else {
        return failure.into();
    };
    let code = data
        .as_ref()
        .and_then(|data| data.get("code"))
        .and_then(Value::as_str);
    match code {
        Some("FS_NOT_FOUND" | "sandbox_mismatch") => AcpFailure::SessionNotFound {
            detail: message.replace(resume_id, "[session]"),
        }
        .into(),
        Some("held_by_other_process") => Stop::Told(CliTurnError::new(
            "cli_failed",
            format!(
                "다른 {LABEL} 창이나 프로세스가 이 대화를 쓰고 있습니다. 그쪽을 닫고 다시 보내 주세요."
            ),
        )),
        _ => failure.into(),
    }
}

async fn require_ask_hook<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    session_id: &str,
) -> Result<(), Stop>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let params = json!({ "sessionId": session_id });
    let is_on = match request(conn, turn, "_x.ai/hooks/list", params).await {
        Ok(listed) => grok_ask_hook::is_on(&listed),
        Err(AcpFailure::Rpc { .. }) => false,
        Err(failure) => return Err(failure.into()),
    };
    if is_on {
        return Ok(());
    }
    if turn.state.resumed_session {
        return Err(AcpFailure::SessionNotFound {
            detail: "승인 질문 훅 없이 만든 대화".to_string(),
        }
        .into());
    }
    Err(Stop::Told(CliTurnError::new(
        "cli_failed",
        format!(
            "{LABEL}이 승인 질문 훅을 켜지 않아 시작하지 않았습니다. {LABEL} CLI를 최신 버전으로 올리거나, 조직 정책이 플러그인 훅을 막는지 확인해 주세요."
        ),
    )))
}

async fn open<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    plan: &AcpTurnPlan,
    opening: &Opening<'_>,
) -> Result<(String, AgentCapabilities), Stop>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let init = request(conn, turn, "initialize", acp_initialize_params()).await?;
    verify_protocol_version(&init)
        .map_err(|_| AcpFailure::Protocol(format!("{LABEL} CLI의 ACP 버전을 지원하지 않습니다")))?;
    let caps = AgentCapabilities::from_init(&init);
    let (http_supported, sse_supported) = mcp_capabilities(&init);
    let entries = turn
        .state
        .external_mcp_server_entries(http_supported, sse_supported);
    let skipped_diagnostics: Vec<String> = if turn.state.should_attach_external_mcp()
        && let Some(ext) = &turn.state.external_mcp
    {
        let attached: BTreeSet<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
        ext.servers
            .iter()
            .filter(|server| !attached.contains(server.server_name.as_str()))
            .map(|server| {
                let kind = match &server.transport {
                    ExternalMcpTransport::Stdio { .. } => "stdio",
                    ExternalMcpTransport::Http {
                        transport_kind: ExternalMcpHttpKind::StreamableHttp,
                        ..
                    } => "http",
                    ExternalMcpTransport::Http {
                        transport_kind: ExternalMcpHttpKind::Sse,
                        ..
                    } => "sse",
                };
                format!(
                    "{LABEL}이 {kind} MCP 서버({})를 지원하지 않아 건너뛰었습니다",
                    server.server_name
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    for message in skipped_diagnostics {
        turn.state.record_diagnostic(message);
    }
    let mut mcp_servers: Vec<Value> = entries.into_iter().map(|(_, entry)| entry).collect();
    if !http_supported {
        turn.state.question_mcp = None;
    }
    if let Some(mcp) = turn.state.active_question_mcp() {
        mcp_servers.push(mcp.acp_server_entry());
    }
    if let Some(routing) = &turn.state.routing {
        if !http_supported
            || mcp_servers
                .iter()
                .any(|entry| entry["name"] == routing.server_entry["name"])
        {
            return Err(AcpFailure::Protocol(format!(
                "{LABEL} 방 도구를 안전하게 연결할 수 없습니다."
            ))
            .into());
        }
        mcp_servers.push(routing.server_entry.clone());
    }
    let mut params = json!({ "cwd": opening.cwd, "mcpServers": mcp_servers });
    if let Some(system_prompt) = opening.system_prompt {
        params["_meta"]["systemPromptOverride"] = match &turn.state.routing {
            Some(routing) => json!(format!(
                "{system_prompt}\nFor this turn the afdesk room MCP server is named {}.",
                routing.server_entry["name"]
            )),
            None => json!(system_prompt),
        };
    }
    if let Some(dir) = opening.ask_hook_dir {
        params["_meta"]["pluginDirs"] = json!([dir]);
    }
    if (plan.tool_profile == ToolProfile::NoTools
        || plan.permission_policy == TurnPermissionPolicy::UnattendedReject)
        && plan.resume_session_id.is_some()
    {
        return Err(Stop::Told(CliTurnError::new(
            crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            format!("{LABEL} 도구 없는 호출에서는 기존 대화를 이어갈 수 없습니다."),
        )));
    }
    let (session_id, mut setup) = if let Some(resume_id) = plan.resume_session_id.as_deref() {
        params["sessionId"] = json!(resume_id);
        let setup = request(conn, turn, "session/resume", params)
            .await
            .map_err(|failure| resume_failure(failure, resume_id))?;
        let session_id = text_field(&setup, "sessionId").unwrap_or_else(|| resume_id.to_string());
        turn.state.resumed_session = true;
        (session_id, setup)
    } else {
        let setup = request(conn, turn, "session/new", params).await?;
        let session_id = text_field(&setup, "sessionId").ok_or_else(|| {
            AcpFailure::Protocol(format!("{LABEL}이 대화 ID를 돌려주지 않았습니다"))
        })?;
        (session_id, setup)
    };
    turn.state.session_id = Some(session_id.clone());
    if turn.state.tool_profile == ToolProfile::NoTools
        || turn.state.permission_policy != TurnPermissionPolicy::FullBypass
    {
        require_ask_hook(conn, turn, &session_id).await?;
    }
    if setup
        .pointer("/modes/currentModeId")
        .is_some_and(|mode| mode != AGENT_MODE_ID)
    {
        let params = json!({ "sessionId": session_id, "modeId": AGENT_MODE_ID });
        request(conn, turn, "session/set_mode", params).await?;
    }
    enum ConfigTarget {
        Model,
        Effort,
    }
    enum ConfigApplyResult {
        Applied,
        Rejected,
    }
    for (target, config_id, wanted) in [
        (ConfigTarget::Model, MODEL_CONFIG_ID, plan.model.as_deref()),
        (
            ConfigTarget::Effort,
            EFFORT_CONFIG_ID,
            plan.effort.as_deref(),
        ),
    ] {
        let Some(wanted) = wanted else {
            continue;
        };
        if config_option_current_value(&setup, config_id).as_deref() == Some(wanted) {
            continue;
        }
        let reject = |kind: &ConfigTarget| match kind {
            ConfigTarget::Model => Stop::Told(CliTurnError::new(
                "unsupported_model",
                format!("{LABEL}이 선택한 모델({wanted})을 적용하지 못했습니다"),
            )),
            ConfigTarget::Effort => Stop::Told(CliTurnError::new(
                "unsupported_effort",
                format!("{LABEL}이 선택한 추론 강도({wanted})를 적용하지 못했습니다"),
            )),
        };
        if matches!(target, ConfigTarget::Effort) && find_config_option(&setup, config_id).is_none()
        {
            return Err(reject(&target));
        }
        let params = json!({ "sessionId": session_id, "configId": config_id, "value": wanted });
        let outcome = match request(conn, turn, "session/set_config_option", params).await {
            Ok(updated) => {
                if updated.get("configOptions").is_some() {
                    setup = updated;
                }
                let confirmed = match target {
                    ConfigTarget::Model => config_option_current_value(&setup, config_id)
                        .is_none_or(|now| now == wanted),
                    ConfigTarget::Effort => {
                        config_option_current_value(&setup, config_id).as_deref() == Some(wanted)
                    }
                };
                if confirmed {
                    ConfigApplyResult::Applied
                } else {
                    ConfigApplyResult::Rejected
                }
            }
            Err(AcpFailure::Rpc { .. }) => ConfigApplyResult::Rejected,
            Err(failure) => return Err(failure.into()),
        };
        if matches!(outcome, ConfigApplyResult::Rejected) {
            return Err(reject(&target));
        }
    }
    turn.state.usage.model = config_option_current_value(&setup, MODEL_CONFIG_ID)
        .or_else(|| effective_model(plan, &setup));
    Ok((session_id, caps))
}

fn known_stop_reason(reason: Option<String>) -> Result<String, AcpFailure> {
    reason
        .filter(|reason| ACP_STOP_REASONS.contains(&reason.as_str()))
        .ok_or_else(|| {
            AcpFailure::Protocol(format!("{LABEL}이 응답을 끝낸 까닭을 보내지 않았습니다"))
        })
}

async fn wait_for_team<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
) -> Result<(), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let mut close_at = None;
    loop {
        let busy = turn.answers.is_busy()
            || !turn.team.open.is_empty()
            || !turn.team.tools.running.is_empty()
            || !turn.state.waiting_approvals.is_empty();
        let wait = if busy {
            close_at = None;
            inactivity_timeout_duration()
        } else {
            close_at
                .get_or_insert_with(|| Instant::now() + FOLLOW_UP_GRACE)
                .saturating_duration_since(Instant::now())
        };
        let frame = match next_frame(conn, turn, wait).await {
            Err(AcpFailure::Exited) if !busy => break,
            frame => frame?,
        };
        match frame {
            Frame::Silent if busy => return Err(silent_too_long()),
            Frame::Silent => break,
            Frame::Approval(settled) => {
                let outcome = turn.settle_approval(&settled);
                send_permission(conn, turn, &settled.request_id, &outcome).await?;
            }
            Frame::Message(message) => {
                handle(conn, turn, &message).await?;
            }
        }
    }
    Ok(())
}

async fn drive<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    turn: &mut GrokTurn<F>,
    plan: &AcpTurnPlan,
    opening: &Opening<'_>,
) -> Result<String, Stop>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let (session_id, caps) = tokio::time::timeout(OPEN_TIMEOUT, open(conn, turn, plan, opening))
        .await
        .map_err(|_| {
            AcpFailure::Protocol(format!(
                "{LABEL}이 {}초 안에 대화를 열지 못했습니다",
                OPEN_TIMEOUT.as_secs()
            ))
        })??;
    let prompt_blocks = build_verified_acp_prompt_blocks(
        &plan.prompt,
        plan,
        caps.can_image_prompt,
        &turn.state.allowed_attachment_roots,
        turn.state.data_dir.as_deref(),
    )
    .await?;
    if let Some(control) = turn.team.control.take()
        && !crate::mcp_schema_compat::is_class_b_disabled()
    {
        let probe = conn
            .send_request(CANCEL_SUBAGENT, json!({"sessionId": session_id}))
            .await?;
        if let Ok(Err(error)) =
            tokio::time::timeout(Duration::from_secs(1), await_reply(conn, turn, probe)).await
            && supports_cancel(&error)
        {
            control
                .stdin_alive
                .store(true, std::sync::atomic::Ordering::Release);
            turn.team.control = Some(control);
        }
    }
    turn.state.capture_updates = true;
    let prompt = json!({
        "sessionId": session_id,
        "prompt": prompt_blocks,
    });
    let prompt_id = conn.send_request("session/prompt", prompt).await?;
    turn.running_prompt = Some(prompt_id);
    turn.state.prompt_dispatched = true;
    turn.state
        .record_evidence(|evidence| evidence.prompt_dispatched = true);
    if let Some(routing) = &turn.state.routing {
        routing.gate.open();
    }
    let result = await_reply(conn, turn, prompt_id).await;
    turn.state.seal_routing_decision();
    let result = result?;
    turn.running_prompt = None;
    turn.absorb_result(&result);
    let named = result
        .get("_meta")
        .and_then(|meta| text_field(meta, "promptId"));
    let already_closed = matches!(turn.answers.first, FirstAnswer::Closed(_));
    match turn.answers.replied(named) {
        None if already_closed => {}
        id => turn.answer_ended(id, None),
    }
    let stop_reason = known_stop_reason(text_field(&result, "stopReason"))?;
    if stop_reason != "end_turn" || turn.team.sessions.is_empty() {
        return Ok(stop_reason);
    }
    wait_for_team(conn, turn).await?;
    let usage = tokio::time::timeout(
        USAGE_TIMEOUT,
        request(
            conn,
            turn,
            "_x.ai/session/usage",
            json!({ "sessionId": session_id }),
        ),
    )
    .await;
    let total = usage.ok().and_then(Result::ok);
    let total = total.as_ref().and_then(|total| total.get("usage"));
    if total.is_none() {
        turn.usage_precision = UsagePrecision::Approximate;
    }
    turn.absorb_usage(total);
    match turn.answers.last_follow_up_stop() {
        Some(reason) => Ok(known_stop_reason(Some(reason.to_string()))?),
        None => Ok(stop_reason),
    }
}

fn silent_too_long() -> AcpFailure {
    AcpFailure::Silent(format!(
        "{LABEL} 응답이 {}초 동안 출력 없이 멈췄습니다",
        inactivity_timeout_duration().as_secs()
    ))
}

fn classify(
    failure: &AcpFailure,
    provider: SupportedProvider,
    stderr: &str,
    disabled_providers: &[String],
) -> CliTurnError {
    match failure {
        AcpFailure::Rpc { message, data, .. } => {
            let data = data.as_ref().unwrap_or(&Value::Null);
            let detail = text_field(data, "message")
                .or_else(|| data.as_str().map(str::to_string))
                .unwrap_or_default();
            let needs_login = message == "Authentication required";
            let status = data
                .get("http_status")
                .and_then(Value::as_i64)
                .or(needs_login.then_some(401));
            let text = format!("{message} {detail}");
            let text = redact_sensitive_text_untruncated(text.trim());
            let lower = text.to_ascii_lowercase();
            if status == Some(429) && !USED_UP_WORDS.iter().any(|word| lower.contains(word)) {
                let text = truncate_utf8_chars(&text, MAX_ACP_ERROR_CHARS);
                return CliTurnError::new(
                    "overloaded",
                    format!(
                        "{LABEL} 요청이 몰려 처리하지 못했습니다. 잠시 뒤 다시 보내 주세요. ({text})"
                    ),
                );
            }
            let report = json!({
                "type": "error",
                "error": {
                    "message": truncate_utf8_chars(&text, MAX_ACP_ERROR_CHARS),
                    "status": status,
                },
            });
            classify_cli_turn_error(
                provider.id(),
                &report.to_string(),
                "",
                None,
                disabled_providers,
            )
        }
        AcpFailure::SessionNotFound { detail } => CliTurnError::new(
            "session_not_found",
            ProviderError::SessionNotFound {
                provider: provider.id(),
                detail: detail.clone(),
            }
            .to_string(),
        ),
        AcpFailure::Exited if !stderr.trim().is_empty() => {
            let tail =
                redact_sensitive_text_untruncated(tail_chars(stderr.trim(), MAX_ACP_ERROR_CHARS));
            classify_cli_turn_error(provider.id(), "", &tail, None, disabled_providers)
        }
        AcpFailure::Exited => CliTurnError::new(
            "cli_failed",
            format!("{LABEL} CLI가 응답을 끝내기 전에 종료되었습니다"),
        ),
        AcpFailure::Silent(message) | AcpFailure::Protocol(message) => {
            CliTurnError::new("cli_failed", message.clone())
        }
        AcpFailure::InvalidVisualDecision(message) => {
            CliTurnError::new("invalid_visual_decision", message.clone())
        }
        AcpFailure::Io(err) => CliTurnError::new(
            "cli_failed",
            format!("{LABEL} CLI 출력을 읽지 못했습니다: {err}"),
        ),
        AcpFailure::IdentityUnverified { reason } => {
            CliTurnError::new(reason.error_code(), reason.user_message())
        }
    }
}

async fn watch_child_groups(groups: &mut DescendantGroups) {
    loop {
        groups.refresh().await;
        tokio::time::sleep(CHILD_GROUP_CHECK_INTERVAL).await;
    }
}

async fn end_process(
    child: &mut tokio::process::Child,
    pgid: Option<u32>,
    mut groups: DescendantGroups,
    grace: Duration,
) {
    let exited = tokio::time::timeout(CHILD_EXIT_GRACE, child.wait())
        .await
        .is_ok();
    let hold = if exited {
        groups.root_ended();
        grace / 2
    } else {
        groups.refresh().await;
        Duration::ZERO
    };
    tokio::join!(
        reap_child_process_group(pgid, grace),
        groups.reap(hold, grace),
    );
    if !exited {
        let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
    }
}

pub(super) async fn run_turn<F>(
    command: Command,
    mut turn_request: AcpTurnRequest<'_, '_>,
    rules: SessionRules<'_>,
    subagent_control: Option<SubagentControlReceiver>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    let plan = turn_request.plan;
    let cwd = absolute_cwd(turn_request.cwd);
    let wrapped = wrapped_binary(command.as_std());
    let data_dir = turn_request
        .sandbox_host
        .and_then(|host| host.data_dir.as_deref());
    let child_env: BTreeMap<String, String> = command
        .as_std()
        .get_envs()
        .filter_map(|(key, value)| Some((key.to_str()?.to_string(), value?.to_str()?.to_string())))
        .collect();
    let login_dirs = data_dir.map(|dir| LoginDirs::for_turn(dir, &child_env));
    let child_home = child_home(&command, turn_request.clear_inherited_env);
    let ask_hook_dir = data_dir
        .map(grok_ask_hook::install)
        .transpose()
        .map_err(|err| {
            CliTurnError::new(
                "cli_failed",
                format!("{LABEL} 승인 질문 훅을 준비하지 못했습니다: {err}"),
            )
        })?
        .map(|dir| dir.display().to_string());
    if plan.permission_policy == TurnPermissionPolicy::BotWorkspaceWrite {
        if ask_hook_dir.is_none() {
            return Err(CliTurnError::new(
                crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                format!(
                    "{LABEL} 봇 작업 폴더 쓰기 경계를 적용할 승인 질문 훅 경로가 없어 시작하지 않았습니다."
                ),
            ));
        }
        if cfg!(target_os = "macos") && wrapped.is_none() {
            return Err(CliTurnError::new(
                crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                format!(
                    "{LABEL} 봇 작업 폴더 쓰기 경계 샌드박스가 적용되지 않아 시작하지 않았습니다."
                ),
            ));
        }
    }
    let routing_server = match plan.routing.clone() {
        Some(tools) => Some(
            super::RoutingMcpServer::start(tools)
                .await
                .map_err(|err| CliTurnError::new("room_routing_unavailable", err.to_string()))?,
        ),
        None => None,
    };
    let reap_grace = pgid_reap_grace_duration();
    let AcpProcess {
        mut child,
        child_pgid,
        mut pgid_guard,
        stdin,
        stdout,
        stderr_task,
        tracked_process,
    } = spawn_acp_process(
        command,
        turn_request.launch_gate,
        turn_request.cli_process_tracker.as_ref(),
        reap_grace,
        LABEL,
    )
    .await?;
    let sink = turn_request.usage_sink.take().unwrap_or_default();
    let mut state = TurnState::new(
        plan.tool_profile,
        sink,
        turn_request.heartbeat_interval,
        on_progress,
    );
    state.routing = routing_server.as_ref().map(|server| {
        let mut attachment = super::RoutingAttachment::new(server);
        attachment.server_entry["name"] = json!(format!(
            "afdesk_{}",
            &uuid::Uuid::new_v4().simple().to_string()[..20]
        ));
        attachment
    });
    state.permission_policy = plan.permission_policy;
    state.cwd = Some(cwd.clone());
    state.login_dirs = login_dirs;
    state.data_dir = data_dir.map(std::path::Path::to_path_buf);
    state.allowed_attachment_roots = build_allowed_attachment_roots(data_dir, plan);
    state.child_home = child_home;
    let mut readable_dirs = collect_attachment_parent_dirs(&plan.attachments);
    for extra in &plan.extra_readable_dirs {
        if !extra.as_os_str().is_empty() && !readable_dirs.iter().any(|d| d == extra) {
            readable_dirs.push(extra.clone());
        }
    }
    state.readable_dirs = readable_dirs;
    state.file_sink = turn_request.file_sink.take();
    state.evidence_sink = turn_request.evidence_sink.take();
    state.question_mcp = turn_request.plan.question_mcp.as_deref().cloned();
    state.external_mcp = turn_request.plan.external_mcp.as_deref().cloned();
    state.tool_approval = turn_request.tool_approval.clone();
    if let Some(approval) = &mut state.tool_approval {
        approval.execution_cwd = Some(cwd.clone());
    }
    let mut team = Team::default();
    if let Some(live) = turn_request.live_progress.take() {
        state.tool_call_reader = Some(AcpToolCallReader::new(live.tx.clone()));
        state.todo_reader = Some(AcpTodoReader::new(live.tx.clone()));
        team.tx = Some(live.tx);
        team.control = subagent_control;
    }
    let mut turn = GrokTurn::new(state, team, rules.asks_user);
    let mut conn = AcpConnection::new(stdin, stdout, turn_request.heartbeat_interval);
    let timeout = turn_timeout_duration();
    let cwd_text = cwd.display().to_string();
    let opening = Opening {
        cwd: &cwd_text,
        system_prompt: rules.system_prompt,
        ask_hook_dir: ask_hook_dir.as_deref(),
    };
    let mut groups = DescendantGroups::of(child_pgid.unwrap_or_default());
    let outcome = tokio::select! {
        biased;
        _ = wait_cancel(turn_request.cancel_rx.take()) => Err(TurnInterrupt::Cancelled),
        _ = tokio::time::sleep(timeout) => Err(TurnInterrupt::TimedOut),
        driven = drive(&mut conn, &mut turn, plan, &opening) => Ok(driven),
        () = watch_child_groups(&mut groups) => Err(TurnInterrupt::Cancelled),
    };
    turn.team.control = None;
    turn.team.pending_stops.clear();
    let leaves_approvals = outcome.is_err() || !turn.state.waiting_approvals.is_empty();
    let approval = turn_request.tool_approval.as_ref();
    settle_waiting_approvals(&mut turn.state, approval.filter(|_| leaves_approvals)).await;
    if matches!(
        outcome,
        Err(_) | Ok(Err(Stop::Agent(AcpFailure::Silent(_))))
    ) {
        begin_cli_stop(turn_request.cli_process_tracker.as_ref()).await;
    }
    if outcome.is_err() {
        let lead = turn.state.session_id.clone();
        let running_prompt = turn.running_prompt;
        let team = &mut turn.team;
        let mut last_result = None;
        conn.cancel_prompt(&mut turn.state, running_prompt, CANCEL_GRACE, |message| {
            team.observe(lead.as_deref(), message);
            if running_prompt.is_some()
                && message.get("method").is_none()
                && message.get("id").and_then(Value::as_u64) == running_prompt
            {
                last_result = message.get("result").cloned();
            }
        })
        .await;
        if let Some(result) = last_result {
            turn.absorb_result(&result);
        }
    }
    turn.team.cancel_open();
    turn.report_partial_usage();
    groups.refresh().await;
    conn.close_stdin();
    end_process(&mut child, child_pgid, groups, reap_grace).await;
    pgid_guard.disarm();
    clear_spawned_cli_process_if_gone(tracked_process).await;
    if matches!(
        outcome,
        Ok(Err(Stop::Agent(AcpFailure::Silent(_)))) | Err(TurnInterrupt::TimedOut)
    ) {
        turn.keep_answer(turn_request.cli_process_tracker.as_ref())
            .await;
    }
    let error = match outcome {
        Ok(Ok(stop_reason)) => return turn.finish(&stop_reason),
        Ok(Err(Stop::Told(error))) => error,
        Ok(Err(Stop::Agent(failure))) => {
            let stderr = collect_stderr(stderr_task).await;
            let exit_code = child.try_wait().ok().flatten().and_then(|exit| exit.code());
            wrapped
                .and_then(|bin| sandbox_exec_spawn_failure(&bin, exit_code, "", stderr.as_bytes()))
                .unwrap_or_else(|| {
                    classify(
                        &failure,
                        plan.provider,
                        &stderr,
                        turn_request.disabled_providers,
                    )
                })
        }
        Err(TurnInterrupt::TimedOut) => CliTurnError::new(
            "cli_timeout",
            format!(
                "{LABEL} 응답이 {}초 안에 끝나지 않았습니다",
                timeout.as_secs()
            ),
        ),
        Err(_) => CliTurnError::new("turn_cancelled", format!("{LABEL} 응답이 취소되었습니다.")),
    };
    Err(turn.attach_unconfirmed_usage(error))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

    use super::super::build_acp_prompt_blocks;
    use super::super::tests::{plan, seed_supervised_tool_approval_context};
    use super::*;
    use crate::providers::drivers::{
        CliProcessRecorder, CliProcessTrackFuture, TrackedCliProcessGuard,
    };
    use crate::tool_approvals::TurnToolApprovalContext;

    type TestTurn = GrokTurn<fn(CliProgressSignal)>;

    struct FakeGrok {
        lines: tokio::io::Lines<BufReader<DuplexStream>>,
        out: DuplexStream,
    }

    impl FakeGrok {
        async fn send(&mut self, message: Value) {
            self.out
                .write_all(format!("{message}\n").as_bytes())
                .await
                .expect("send to runner");
        }

        async fn receive(&mut self) -> Value {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
                .await
                .expect("runner sent nothing")
                .expect("read runner")
                .expect("runner closed");
            serde_json::from_str(&line).expect("runner json")
        }

        async fn reply(&mut self, method: &str, result: Value) {
            let request = self.receive().await;
            assert_eq!(request["method"], method);
            self.send(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }))
                .await;
        }

        async fn open(&mut self) -> Value {
            self.reply("initialize", json!({ "protocolVersion": 1 }))
                .await;
            self.reply("session/new", json!({ "sessionId": "lead" }))
                .await;
            let mut prompt = self.receive().await;
            if prompt["method"] == "_x.ai/hooks/list" {
                self.list_hooks(&prompt, true).await;
                prompt = self.receive().await;
            }
            assert_eq!(prompt["method"], "session/prompt");
            prompt["id"].clone()
        }

        async fn list_hooks(&mut self, request: &Value, ours_is_on: bool) {
            let hooks = json!([
                { "name": "plugin/other/hooks:pre_tool_use[0].hooks[0]", "disabled": false },
                {
                    "name": "plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]",
                    "matcher": "^Bash$",
                    "disabled": false,
                },
                {
                    "name": "plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]",
                    "matcher": "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$",
                    "disabled": !ours_is_on,
                },
            ]);
            self.send(json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": { "result": { "hooks": hooks } },
            }))
            .await;
        }

        async fn queue(&mut self, running: Option<&str>) {
            let mut params = json!({ "sessionId": "lead" });
            if let Some(id) = running {
                params["runningPromptId"] = json!(id);
            }
            self.send(
                json!({ "jsonrpc": "2.0", "method": "_x.ai/queue/changed", "params": params }),
            )
            .await;
        }

        async fn end_turn(&mut self, prompt: &Value, meta: Value) {
            self.send(json!({
                "jsonrpc": "2.0",
                "id": prompt,
                "result": { "stopReason": "end_turn", "_meta": meta },
            }))
            .await;
        }

        async fn notify(&mut self, method: &str, session: &str, update: Value) {
            self.send(json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": { "sessionId": session, "update": update },
            }))
            .await;
        }

        async fn say(&mut self, text: &str) {
            let update = json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text },
            });
            self.notify("session/update", "lead", update).await;
        }

        async fn lead_tool(&mut self, title: &str, status: &str) {
            let update = json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": format!("call-{title}"),
                "title": title,
                "status": status,
            });
            self.notify("session/update", "lead", update).await;
        }

        async fn teammate(&mut self, event: &str, id: &str) {
            self.teammate_of("lead", event, id).await;
        }

        async fn teammate_of(&mut self, parent: &str, event: &str, id: &str) {
            let update = json!({
                "sessionUpdate": event,
                "subagent_id": id,
                "parent_session_id": parent,
                "child_session_id": id,
                "status": "completed",
            });
            self.notify("_x.ai/session_notification", "lead", update)
                .await;
        }

        async fn in_answer(&mut self, prompt_id: &str, kind: &str, text: &str) {
            self.send(json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "lead",
                    "update": {
                        "sessionUpdate": kind,
                        "content": { "type": "text", "text": text },
                    },
                    "_meta": { "promptId": prompt_id },
                },
            }))
            .await;
        }

        async fn end_answer(&mut self, prompt_id: &str, stop_reason: &str) {
            let update = json!({
                "sessionUpdate": "turn_completed",
                "prompt_id": prompt_id,
                "stop_reason": stop_reason,
            });
            self.notify("_x.ai/session_notification", "lead", update)
                .await;
        }

        async fn ask(&mut self, id: u64, requester: &str, kind: &str, path: &str) {
            self.send(json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "session/request_permission",
                "params": {
                    "sessionId": "lead",
                    "toolCall": {
                        "toolCallId": format!("call-{id}"),
                        "kind": kind,
                        "title": format!(
                            "tool {id} — hook 'plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]' asks for confirmation"
                        ),
                        "rawInput": { "file_path": path },
                        "_meta": { "x.ai/requestingSessionId": requester },
                    },
                    "options": [
                        { "optionId": "always", "kind": "allow_always" },
                        { "optionId": "once", "kind": "allow_once" },
                        { "optionId": "no", "kind": "reject_once" },
                    ],
                },
            }))
            .await;
        }

        async fn decision(&mut self) -> (Value, Value) {
            let reply = self.receive().await;
            (
                reply["id"].clone(),
                reply["result"]["outcome"]["optionId"].clone(),
            )
        }
    }

    type TestConnection = AcpConnection<DuplexStream, DuplexStream>;

    fn start(
        policy: TurnPermissionPolicy,
        approval: Option<TurnToolApprovalContext>,
        cwd: &Path,
    ) -> (FakeGrok, TestConnection, TestTurn) {
        let (to_agent, agent_in) = tokio::io::duplex(1 << 16);
        let (agent_out, from_agent) = tokio::io::duplex(1 << 16);
        let fake = FakeGrok {
            lines: BufReader::new(agent_in).lines(),
            out: agent_out,
        };
        let beat = Duration::from_secs(60);
        let ignore: fn(CliProgressSignal) = |_| {};
        let mut state = TurnState::new(ToolProfile::WriteWorker, Default::default(), beat, ignore);
        state.permission_policy = policy;
        state.cwd = Some(cwd.to_path_buf());
        state.tool_approval = approval;
        (
            fake,
            AcpConnection::new(to_agent, from_agent, beat),
            GrokTurn::new(state, Team::default(), true),
        )
    }

    const OPENING: Opening<'static> = Opening {
        cwd: "/w",
        system_prompt: None,
        ask_hook_dir: Some("/hooks"),
    };

    fn approve(approval: &TurnToolApprovalContext, request_id: &str) -> bool {
        let now = chrono::Utc::now().to_rfc3339();
        let rows = approval
            .db
            .list_session_tool_approvals(Some(&approval.session_id), None, &now)
            .expect("list approvals");
        let Some(row) = rows.iter().find(|row| row.request_id == request_id) else {
            return false;
        };
        approval
            .db
            .decide_session_tool_approval(&af_desk_db::DecideSessionToolApprovalInput {
                approval_id: &row.approval_id,
                expected_session_id: Some(&approval.session_id),
                action_hash: &row.action_hash,
                decision: af_desk_db::TOOL_APPROVAL_DECISION_APPROVE,
                decision_reason: None,
                decided_by: "user:test",
                now_rfc3339: &now,
            })
            .expect("approve");
        approval.broker.notify_decided(&row.approval_id);
        true
    }

    async fn approve_when_asked(approval: &TurnToolApprovalContext, request_id: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !approve(approval, request_id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("approval card never appeared");
    }

    #[tokio::test]
    async fn waiting_approval_does_not_block_others_and_each_answer_goes_to_its_request() {
        let dir = std::env::temp_dir().join(format!("af-grok-ask-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("workspace");
        let (_, approval, _) = seed_supervised_tool_approval_context("turn-grok", &dir);
        let (mut grok, mut conn, mut turn) = start(
            TurnPermissionPolicy::WorkspaceAutoEdit,
            Some(approval.clone()),
            &dir,
        );
        let (_, _, mut readonly) =
            start(TurnPermissionPolicy::ReadOnly, Some(approval.clone()), &dir);
        readonly.state.capture_updates = true;
        readonly.state.session_id = Some("lead".to_owned());
        let duplicate = json!({
            "sessionId":"lead",
            "_meta":{"agy.security.warning":"read-only edit"},
            "toolCall":{"toolCallId":"call-9","title":"edit","kind":"edit"},
            "options":[{"optionId":"r","kind":"reject_once"},{"optionId":"r","kind":"allow_always"}]
        });
        assert_eq!(
            readonly.judge_permission(&json!(9), &duplicate),
            Some(json!({"outcome":"cancelled"}))
        );
        assert_eq!(readonly.denied.len(), 1);
        assert!(readonly.state.waiting_approvals.is_empty());
        let plan = plan(ToolProfile::WriteWorker);
        let agent = async {
            let prompt = grok.open().await;
            grok.ask(10, "lead", "execute", "a").await;
            grok.teammate("subagent_spawned", "mate").await;
            grok.ask(11, "mate", "execute", "b").await;
            grok.ask(12, "stranger", "execute", "c").await;
            assert_eq!(grok.decision().await, (json!(12), json!("no")));
            grok.ask(13, "lead", "edit", "notes.txt").await;
            assert_eq!(grok.decision().await, (json!(13), json!("once")));
            grok.ask(15, "lead", "edit", ".npmrc").await;
            assert_eq!(grok.decision().await, (json!(15), json!("no")));
            grok.ask(14, "lead", "edit", ".git/hooks/pre-commit").await;
            approve_when_asked(&approval, "14:call-14").await;
            assert_eq!(grok.decision().await, (json!(14), json!("once")));
            approve_when_asked(&approval, "11:call-11").await;
            assert_eq!(grok.decision().await, (json!(11), json!("once")));
            approve_when_asked(&approval, "10:call-10").await;
            assert_eq!(grok.decision().await, (json!(10), json!("once")));
            for (id, session) in [(16, "lead"), (17, "mate")] {
                grok.ask(id, session, "execute", "d").await;
                let ended = json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": format!("call-{id}"),
                    "status": "failed",
                });
                grok.notify("session/update", session, ended).await;
                assert_eq!(grok.decision().await, (json!(id), json!("no")));
            }
            let result = json!({ "stopReason": "cancelled" });
            grok.send(json!({ "jsonrpc": "2.0", "id": prompt, "result": result }))
                .await;
        };
        let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
        let stop = stop.ok().expect("turn ends");
        let error = turn.finish(&stop).err().expect("refused tool is a failure");
        assert_eq!(error.code, "tool_denied");
        assert!(error.message.contains("tool 12"), "{}", error.message);
        assert!(!error.message.contains("hook"), "{}", error.message);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[tokio::test(start_paused = true)]
    async fn background_teammate_answer_and_whole_team_usage_reach_the_result() {
        let (mut grok, mut conn, mut turn) =
            start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        turn.team.tx = Some(tx);
        let files = crate::cli_turn_types::FileEvidenceSink::default();
        turn.state.file_sink = Some(files.clone());
        let plan = plan(ToolProfile::WriteWorker);
        let agent = async {
            let prompt = grok.open().await;
            grok.teammate("subagent_finished", "never-started").await;
            grok.teammate("subagent_spawned", "mate").await;
            grok.teammate("subagent_spawned", "other").await;
            grok.say("started").await;
            let first = json!({
                "stopReason": "end_turn",
                "_meta": {
                    "promptId": "first",
                    "totalTokens": 26_733,
                    "usage": {
                        "inputTokens": 101_387,
                        "outputTokens": 1_728,
                        "cachedReadTokens": 77_056,
                    },
                },
            });
            grok.send(json!({ "jsonrpc": "2.0", "id": prompt, "result": first }))
                .await;
            let follow_up = "subagent-completed-mate#1";
            for told in ["<task>\ntask_id: mate\n", "<task>\ntask_id: other\n"] {
                grok.in_answer(follow_up, "user_message_chunk", told).await;
            }
            grok.teammate("subagent_finished", "mate").await;
            let edit = json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "mate-edit",
                "kind": "edit",
                "status": "completed",
                "locations": [{ "path": "/w/mate.txt" }],
            });
            grok.notify("session/update", "mate", edit).await;
            grok.teammate("subagent_finished", "other").await;
            tokio::time::sleep(Duration::from_secs(60)).await;
            grok.in_answer(follow_up, "agent_message_chunk", "teammates said 42 49")
                .await;
            grok.end_answer(follow_up, "end_turn").await;
            let whole_team = json!({
                "inputTokens": 191_859,
                "outputTokens": 3_057,
                "cachedReadTokens": 140_032,
            });
            grok.reply("_x.ai/session/usage", json!({ "usage": whole_team }))
                .await;
        };
        let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
        turn.absorb_usage(Some(&json!({
            "inputTokens": 23_262,
            "outputTokens": 527,
            "usageIsIncomplete": true,
        })));
        assert!(!turn.usage_is_partial);
        assert!(files.lock().expect("files").has_records());
        let stop = stop.ok().expect("turn ends");
        let Ok(output) = turn.finish(&stop) else {
            panic!("the whole team finished");
        };
        assert_eq!(output.parsed.text, "started\n\nteammates said 42 49");
        assert_eq!(output.team_results, TeamResults::Collected);
        let usage = output.usage.expect("usage");
        assert_eq!(
            usage.input_tokens + usage.cache_read_tokens + usage.output_tokens,
            194_916
        );
        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let NormalizedProgressEvent::Subagent {
                child_id, status, ..
            } = event
            {
                seen.push((child_id, status));
            }
        }
        assert_eq!(
            seen,
            [
                ("mate".to_string(), SubagentState::Working),
                ("other".to_string(), SubagentState::Working),
                ("mate".to_string(), SubagentState::Completed),
                ("other".to_string(), SubagentState::Completed),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn turn_closes_after_the_last_follow_up_answer_or_when_none_starts() {
        enum Case {
            FollowUp(&'static str),
            NoFollowUp { usage: Value },
            LeaderWaitedForMate,
            UnnamedFirst { told_late: bool, follow_up: bool },
        }
        let usage = || json!({ "inputTokens": 900, "outputTokens": 9 });
        let missing = |precision| Some(("started", TeamResults::Missing(precision)));
        for (case, expected) in [
            (
                Case::FollowUp("end_turn"),
                Some(("started\n\nalready told", TeamResults::Collected)),
            ),
            (Case::FollowUp("max_tokens"), None),
            (
                Case::NoFollowUp { usage: usage() },
                missing(UsagePrecision::Exact),
            ),
            (
                Case::NoFollowUp { usage: Value::Null },
                missing(UsagePrecision::Approximate),
            ),
            (
                Case::LeaderWaitedForMate,
                Some(("started", TeamResults::Collected)),
            ),
            (
                Case::UnnamedFirst {
                    told_late: false,
                    follow_up: true,
                },
                Some(("started\n\nalready told", TeamResults::Collected)),
            ),
            (
                Case::UnnamedFirst {
                    told_late: true,
                    follow_up: true,
                },
                Some(("started\n\nalready told", TeamResults::Collected)),
            ),
            (
                Case::UnnamedFirst {
                    told_late: true,
                    follow_up: false,
                },
                missing(UsagePrecision::Exact),
            ),
        ] {
            let (mut grok, mut conn, mut turn) =
                start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
            let plan = plan(ToolProfile::WriteWorker);
            let leader_waits = matches!(case, Case::LeaderWaitedForMate);
            let unnamed_first = matches!(case, Case::UnnamedFirst { .. });
            let total_input = match &case {
                Case::NoFollowUp { usage } if usage.is_null() => 0,
                _ => 900,
            };
            let opened_at = Instant::now();
            let agent = async {
                let prompt = grok.open().await;
                if leader_waits {
                    grok.lead_tool("spawn_subagent", "in_progress").await;
                    grok.lead_tool("late", "in_progress").await;
                    let not_a_tool = json!({
                        "sessionUpdate": "usage_update",
                        "toolCallId": "ghost",
                        "status": "in_progress",
                    });
                    grok.notify("session/update", "lead", not_a_tool).await;
                }
                grok.teammate("subagent_spawned", "mate").await;
                if leader_waits {
                    let second_call = json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": "call-second",
                        "title": "spawn_subagent",
                        "status": "in_progress",
                    });
                    grok.notify("session/update", "lead", second_call).await;
                    grok.teammate_of("mate", "subagent_spawned", "grandchild")
                        .await;
                    grok.teammate("subagent_spawned", "other").await;
                    grok.teammate("subagent_finished", "other").await;
                    grok.teammate_of("mate", "subagent_finished", "grandchild")
                        .await;
                    let second_done = json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "call-second",
                        "status": "completed",
                    });
                    grok.notify("session/update", "lead", second_done).await;
                }
                grok.teammate("subagent_finished", "mate").await;
                if leader_waits {
                    grok.lead_tool("spawn_subagent", "completed").await;
                }
                grok.say("started").await;
                if unnamed_first {
                    grok.end_turn(&prompt, json!({})).await;
                } else {
                    grok.end_answer("first", "end_turn").await;
                    grok.end_turn(&prompt, json!({ "promptId": "first" })).await;
                }
                let usage = match case {
                    Case::FollowUp(stop_reason) => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        let id = "subagent-completed-mate#1";
                        grok.in_answer(id, "agent_message_chunk", "already told")
                            .await;
                        grok.end_answer(id, stop_reason).await;
                        json!({ "usage": usage() })
                    }
                    Case::NoFollowUp { usage } if usage.is_null() => json!({}),
                    Case::NoFollowUp { usage } => json!({ "usage": usage }),
                    Case::UnnamedFirst {
                        told_late,
                        follow_up,
                    } => {
                        if told_late {
                            grok.end_answer("first", "end_turn").await;
                        }
                        if follow_up {
                            let id = "subagent-completed-mate#1";
                            grok.in_answer(id, "agent_message_chunk", "already told")
                                .await;
                            grok.end_answer(id, "end_turn").await;
                        }
                        json!({ "usage": usage() })
                    }
                    Case::LeaderWaitedForMate => {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        grok.lead_tool("late", "completed").await;
                        json!({ "usage": usage() })
                    }
                };
                grok.reply("_x.ai/session/usage", usage).await;
                grok
            };
            let (_grok, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
            let stop = stop.ok().expect("turn ends");
            if leader_waits {
                assert!(opened_at.elapsed() >= Duration::from_secs(10) + FOLLOW_UP_GRACE);
            }
            assert_eq!(turn.state.usage.input_tokens, total_input);
            let output = turn.finish(&stop).ok();
            let seen = output
                .as_ref()
                .map(|output| (output.parsed.text.as_str(), output.team_results));
            assert_eq!(seen, expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn follow_up_that_overlaps_the_first_reply_is_read_to_its_end_and_no_further() {
        for reply_names_its_prompt in [true, false] {
            let (mut grok, mut conn, mut turn) =
                start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
            let plan = plan(ToolProfile::WriteWorker);
            let follow_up = "subagent-completed-mate#1";
            let agent = async {
                let prompt = grok.open().await;
                grok.queue(Some("first")).await;
                grok.teammate("subagent_spawned", "mate").await;
                grok.teammate("subagent_finished", "mate").await;
                grok.say("started").await;
                grok.end_answer("first", "end_turn").await;
                grok.queue(Some(follow_up)).await;
                grok.in_answer(follow_up, "agent_message_chunk", "mate said ")
                    .await;
                let meta = if reply_names_its_prompt {
                    json!({ "promptId": "first" })
                } else {
                    json!({})
                };
                grok.end_turn(&prompt, meta).await;
                tokio::time::sleep(Duration::from_secs(20)).await;
                grok.in_answer(follow_up, "agent_message_chunk", "42").await;
                grok.end_answer(follow_up, "end_turn").await;
                grok.in_answer(follow_up, "usage_update", "late").await;
                grok.queue(Some(follow_up)).await;
                grok.reply("_x.ai/session/usage", json!({})).await;
            };
            let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
            let stop = stop.ok().expect("turn ends");
            let Ok(output) = turn.finish(&stop) else {
                panic!("both answers ended");
            };
            assert_eq!(output.parsed.text, "started\n\nmate said 42");
            assert_eq!(output.team_results, TeamResults::Collected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn conversation_without_the_ask_hook_is_not_used() {
        for resumed in [true, false] {
            let (mut grok, mut conn, mut turn) =
                start(TurnPermissionPolicy::Supervised, None, Path::new("/w"));
            let mut plan = plan(ToolProfile::WriteWorker);
            plan.resume_session_id = resumed.then(|| "lead".to_string());
            let agent = async {
                grok.reply("initialize", json!({ "protocolVersion": 1 }))
                    .await;
                let opening = grok.receive().await;
                assert_eq!(opening["params"]["_meta"]["pluginDirs"], json!(["/hooks"]));
                grok.send(json!({
                    "jsonrpc": "2.0",
                    "id": opening["id"],
                    "result": { "sessionId": "lead" },
                }))
                .await;
                let listing = grok.receive().await;
                grok.list_hooks(&listing, false).await;
            };
            let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
            match stop.err().expect("not started") {
                Stop::Agent(AcpFailure::SessionNotFound { .. }) => assert!(resumed),
                Stop::Told(error) => assert!(!resumed, "{}", error.message),
                Stop::Agent(failure) => panic!("{failure:?}"),
            }
        }
    }

    #[derive(Default)]
    struct KeptAnswer(std::sync::Mutex<Option<String>>);

    impl CliProcessRecorder for KeptAnswer {
        fn record_spawned(
            &self,
            _: u32,
        ) -> CliProcessTrackFuture<Result<Box<dyn TrackedCliProcessGuard>, CliTurnError>> {
            Box::pin(std::future::pending())
        }

        fn keep_unfinished_answer(&self, answer: String) -> CliProcessTrackFuture<()> {
            *self.0.lock().expect("answer") = Some(answer);
            Box::pin(std::future::ready(()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn answer_before_a_teammate_went_silent_is_kept() {
        let (mut grok, mut conn, mut turn) =
            start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        let plan = plan(ToolProfile::WriteWorker);
        let agent = async {
            let prompt = grok.open().await;
            grok.teammate("subagent_spawned", "mate").await;
            grok.say("started").await;
            let end = json!({ "stopReason": "end_turn", "_meta": { "promptId": "first" } });
            grok.send(json!({ "jsonrpc": "2.0", "id": prompt, "result": end }))
                .await;
            grok.in_answer("second", "agent_message_chunk", "half")
                .await;
        };
        let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
        assert!(matches!(stop, Err(Stop::Agent(AcpFailure::Silent(_)))));
        let kept = Arc::new(KeptAnswer::default());
        turn.keep_answer(Some(&CliProcessTracker::new(kept.clone())))
            .await;
        assert_eq!(
            kept.0.lock().expect("answer").as_deref(),
            Some("started\n\nhalf")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn conversation_left_in_plan_mode_can_edit_again() {
        let (mut grok, mut conn, mut turn) =
            start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        let mut plan = plan(ToolProfile::WriteWorker);
        plan.resume_session_id = Some("lead".to_string());
        let mut headers = BTreeMap::new();
        headers.insert(
            "Authorization".to_string(),
            "Bearer resume-sse-secret-5011".to_string(),
        );
        turn.state.external_mcp = Some(crate::providers::ExternalMcpAttachment {
            servers: vec![crate::providers::ExternalMcpServer {
                install_id: "resume-sse".to_string(),
                server_name: "resume-sse".to_string(),
                display_name: "Resume SSE".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["lucky_word".to_string()],
                transport: ExternalMcpTransport::Http {
                    transport_kind: ExternalMcpHttpKind::Sse,
                    url: "http://127.0.0.1:9911/sse".to_string(),
                    headers,
                    secret_header_keys: vec!["Authorization".to_string()],
                },
            }],
            mcp_config_path: None,
        });
        let agent = async {
            grok.reply(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": { "mcpCapabilities": { "http": true, "sse": true } }
                }),
            )
            .await;
            let resume = grok.receive().await;
            assert_eq!(resume["method"], "session/resume");
            assert_eq!(
                resume["params"]["mcpServers"],
                json!([{
                    "type": "sse",
                    "name": "resume-sse",
                    "url": "http://127.0.0.1:9911/sse",
                    "headers": [{ "name": "Authorization", "value": "Bearer resume-sse-secret-5011" }],
                }])
            );
            let setup = json!({ "modes": { "currentModeId": "plan" } });
            grok.send(json!({ "jsonrpc": "2.0", "id": resume["id"], "result": setup }))
                .await;
            let change = grok.receive().await;
            assert_eq!(change["method"], "session/set_mode");
            assert_eq!(change["params"]["modeId"], "default");
            grok.send(json!({ "jsonrpc": "2.0", "id": change["id"], "result": null }))
                .await;
            let prompt = grok.receive().await;
            assert_eq!(prompt["method"], "session/prompt");
            let end = json!({ "stopReason": "end_turn" });
            grok.send(json!({ "jsonrpc": "2.0", "id": prompt["id"], "result": end }))
                .await;
        };
        let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan, &OPENING));
        assert!(stop.is_ok());

        let (mut grok_no_sse, mut conn_no_sse, mut turn_no_sse) =
            start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        turn_no_sse.state.external_mcp = turn.state.external_mcp.clone();
        let no_sse_plan = plan.clone();
        let no_sse_agent = async {
            grok_no_sse
                .reply(
                    "initialize",
                    json!({
                        "protocolVersion": 1,
                        "agentCapabilities": { "mcpCapabilities": { "http": true, "sse": false } }
                    }),
                )
                .await;
            let resume = grok_no_sse.receive().await;
            assert_eq!(resume["method"], "session/resume");
            assert_eq!(resume["params"]["mcpServers"], json!([]));
            let setup = json!({ "modes": { "currentModeId": "default" } });
            grok_no_sse
                .send(json!({ "jsonrpc": "2.0", "id": resume["id"], "result": setup }))
                .await;
            let prompt = grok_no_sse.receive().await;
            assert_eq!(prompt["method"], "session/prompt");
            let end = json!({ "stopReason": "end_turn" });
            grok_no_sse
                .send(json!({ "jsonrpc": "2.0", "id": prompt["id"], "result": end }))
                .await;
        };
        let (_, stop_no_sse) = tokio::join!(
            no_sse_agent,
            drive(&mut conn_no_sse, &mut turn_no_sse, &no_sse_plan, &OPENING)
        );
        assert!(stop_no_sse.is_ok());
        assert!(
            turn_no_sse.state.diagnostics.iter().any(|line| {
                line.contains("sse")
                    && line.contains("resume-sse")
                    && !line.contains("http://127.0.0.1:9911/sse")
                    && !line.contains("resume-sse-secret-5011")
            }),
            "expected safe skip diagnostic, got {:?}",
            turn_no_sse.state.diagnostics
        );
    }

    #[tokio::test]
    async fn closed_login_dirs_are_refused_and_read_only_allows_web_while_no_tools_denies() {
        let data = std::env::temp_dir().join(format!("af-grok-login-{}", uuid::Uuid::new_v4()));
        let dirs = LoginDirs::for_data_dir(&data);
        let login_dir = dirs.closed().first().expect("login dir").clone();
        let secret = login_dir.join("auth.json").display().to_string();
        for (profile, policy, kind, path, expected) in [
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                "read",
                secret.as_str(),
                "no",
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                "fetch",
                secret.as_str(),
                "no",
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                "fetch",
                "notes.txt",
                "once",
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                "fetch",
                "notes.txt",
                "once",
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                "web",
                "notes.txt",
                "once",
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                "fetch",
                "notes.txt",
                "no",
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                "web",
                "notes.txt",
                "no",
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                "fetch",
                "notes.txt",
                "no",
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                "web",
                "notes.txt",
                "no",
            ),
        ] {
            let (_, _, mut turn) = start(policy, None, Path::new("/w"));
            turn.asks_user = false;
            turn.state.tool_profile = profile;
            turn.state.capture_updates = true;
            turn.state.session_id = Some("lead".to_string());
            turn.state.login_dirs = Some(dirs.clone());
            let params = json!({
                "sessionId": "lead",
                "toolCall": {
                    "toolCallId": "call",
                    "kind": kind,
                    "title": "tool",
                    "rawInput": { "file_path": path },
                },
                "options": [
                    { "optionId": "once", "kind": "allow_once" },
                    { "optionId": "no", "kind": "reject_once" },
                ],
            });
            let outcome = turn.judge_permission(&json!(1), &params).expect("decided");
            assert_eq!(
                outcome["optionId"], expected,
                "{profile:?} {policy:?} {kind}"
            );
        }
    }

    #[test]
    fn busy_server_is_not_a_used_up_limit() {
        for (reason, code) in [
            ("Too Many Requests", "overloaded"),
            ("You have hit your usage limit", "usage_limit_reached"),
        ] {
            let failure = AcpFailure::from_rpc_error(&json!({
                "code": -32603,
                "message": "Internal error",
                "data": {
                    "message": format!("API error (status 429 Too Many Requests): {reason}"),
                    "http_status": 429,
                },
            }));
            let error = classify(&failure, SupportedProvider::Grok, "", &[]);
            assert_eq!(error.code, code, "{}", error.message);
        }
    }

    #[tokio::test]
    async fn cut_off_answer_is_a_failure() {
        for stop in ["max_tokens", "max_turn_requests", "refusal", "cancelled"] {
            let (_, _, mut turn) = start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
            turn.said.push("half an answer".to_string());
            assert!(turn.finish(stop).is_err(), "{stop}");
        }
        for stop in ["end_turn", "cancelled"] {
            let (_, _, mut turn) = start(TurnPermissionPolicy::Supervised, None, Path::new("/w"));
            turn.denied.push(Denial {
                by_user: true,
                tool: "rm".to_string(),
            });
            let error = turn.finish(stop).err().expect("nothing was answered");
            assert_eq!(error.code, "tool_denied", "{stop}");
        }
    }

    #[tokio::test]
    async fn bot_workspace_write_enforces_boundary_even_with_asks_user_and_fails_closed_without_guard()
     {
        let root = std::env::temp_dir().join(format!("af-grok-bww-{}", uuid::Uuid::new_v4()));
        let ws = root.join("ws");
        std::fs::create_dir_all(ws.join(".git")).expect("mkdir .git");
        std::fs::create_dir_all(ws.join(".agent-flow")).expect("mkdir .agent-flow");
        std::fs::create_dir_all(ws.join("sub/.git")).expect("mkdir sub/.git");
        let (_db, approval, _session_id) =
            seed_supervised_tool_approval_context("turn-grok-bww", &ws);
        let (_, _, mut turn) = start(TurnPermissionPolicy::BotWorkspaceWrite, Some(approval), &ws);
        turn.asks_user = true;
        turn.state.capture_updates = true;
        turn.state.session_id = Some("lead".to_string());
        for (kind, path, expected) in [
            ("edit", ws.join("ok.txt").display().to_string(), "once"),
            ("edit", root.join("outside.txt").display().to_string(), "no"),
            ("edit", ws.join(".git/config").display().to_string(), "no"),
            (
                "edit",
                ws.join(".agent-flow/state").display().to_string(),
                "no",
            ),
            ("edit", ws.join("sub/.git/HEAD").display().to_string(), "no"),
            ("edit", ws.join(".GIT/config").display().to_string(), "no"),
            ("execute", ws.join("ok.txt").display().to_string(), "no"),
        ] {
            let params = json!({
                "sessionId": "lead",
                "toolCall": {
                    "toolCallId": "call-bww",
                    "kind": kind,
                    "title": "tool",
                    "rawInput": { "file_path": path },
                },
                "options": [
                    { "optionId": "once", "kind": "allow_once" },
                    { "optionId": "no", "kind": "reject_once" },
                ],
            });
            let reply = turn
                .judge_permission(&json!(1), &params)
                .expect("BotWorkspaceWrite must decide without asking a person");
            assert_eq!(reply["optionId"], expected, "{kind} {path}");
        }

        let marker = root.join("spawned");
        let fake = root.join("fake-grok.sh");
        std::fs::write(&fake, format!("#!/bin/sh\n: > '{}'\n", marker.display())).expect("script");
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
        let mut plan = plan(ToolProfile::WriteWorker);
        plan.permission_policy = TurnPermissionPolicy::BotWorkspaceWrite;
        let err = run_turn(
            Command::new(&fake),
            AcpTurnRequest {
                plan: &plan,
                cwd: &ws,
                heartbeat_interval: Duration::from_secs(60),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                cancel_rx: None,
                launch_gate: None,
                tool_approval: None,
                live_progress: None,
                sandbox_host: None,
                clear_inherited_env: false,
                auth_records: &crate::providers::agy_usage_probe::AgyProvenanceUsageCache::default(
                ),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            SessionRules {
                system_prompt: None,
                asks_user: false,
            },
            None,
            |_| {},
        )
        .await
        .err()
        .expect("BotWorkspaceWrite without guard must fail closed");
        assert_eq!(err.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
        assert!(!marker.exists(), "must not spawn without guard: {err:?}");

        if cfg!(target_os = "macos") {
            let data_dir = root.join("data-hook");
            std::fs::create_dir_all(&data_dir).expect("mkdir data_hook");
            let host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
                data_dir: Some(data_dir),
                ..Default::default()
            };
            let unwrapped_err = run_turn(
                Command::new(&fake),
                AcpTurnRequest {
                    plan: &plan,
                    cwd: &ws,
                    heartbeat_interval: Duration::from_secs(60),
                    usage_sink: None,
                    file_sink: None,
                    evidence_sink: None,
                    cancel_rx: None,
                    launch_gate: None,
                    tool_approval: None,
                    live_progress: None,
                    sandbox_host: Some(&host),
                    clear_inherited_env: false,
                    auth_records:
                        &crate::providers::agy_usage_probe::AgyProvenanceUsageCache::default(),
                    chat_id: None,
                    cli_process_tracker: None,
                    expected_session_identity: None,
                    disabled_providers: &[],
                },
                SessionRules {
                    system_prompt: None,
                    asks_user: false,
                },
                None,
                |_| {},
            )
            .await
            .err()
            .expect("BotWorkspaceWrite without macOS wrapper must fail closed");
            assert_eq!(
                unwrapped_err.code,
                crate::providers::CAPABILITY_UNAVAILABLE_CODE
            );
            assert!(
                unwrapped_err.message.contains("샌드박스가 적용되지 않아"),
                "{unwrapped_err:?}"
            );
            assert!(
                !marker.exists(),
                "must not spawn unwrapped command on macOS: {unwrapped_err:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn image_attachment_sent_when_supported_and_blocked_when_unsafe() {
        let root = std::env::temp_dir().join(format!("af-grok-img-{}", uuid::Uuid::new_v4()));
        let att_root = root.join("chat-attachments");
        let att_dir = att_root.join("sessions-v2").join("s1");
        let outside_dir = root.join("outside");
        std::fs::create_dir_all(&att_dir).expect("att dir");
        std::fs::create_dir_all(&outside_dir).expect("outside dir");
        let png_bytes = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        let valid_png = att_dir.join("probe.png");
        std::fs::write(&valid_png, png_bytes).expect("valid png");
        let outside_png = outside_dir.join("secret.png");
        std::fs::write(&outside_png, png_bytes).expect("outside png");
        let fake_png = att_dir.join("fake.png");
        std::fs::write(&fake_png, b"not-a-png").expect("fake png");
        let oversized_png = att_dir.join("huge.png");
        let mut huge = png_bytes.to_vec();
        huge.resize(crate::chat_attachments::MAX_SINGLE_ATTACHMENT_BYTES + 1, 0);
        std::fs::write(&oversized_png, &huge).expect("huge png");

        let make_att = |id: &str, path: &Path, num: Option<u32>| {
            crate::chat_attachments::SavedChatAttachment {
                id: id.to_string(),
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                mime_type: "image/png".to_string(),
                size_bytes: png_bytes.len(),
                path: path.to_path_buf(),
                is_image: true,
                image_number: num,
            }
        };

        let (mut grok, mut conn, mut turn) =
            start(TurnPermissionPolicy::FullBypass, None, &outside_dir);
        turn.state.allowed_attachment_roots = vec![att_root.clone()];
        let mut plan_ok = plan(ToolProfile::WriteWorker);
        plan_ok.attachments = vec![make_att("ok", &valid_png, Some(1))];
        let agent = async {
            grok.reply(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": { "promptCapabilities": { "image": true } }
                }),
            )
            .await;
            grok.reply("session/new", json!({ "sessionId": "lead" }))
                .await;
            let prompt = grok.receive().await;
            assert_eq!(prompt["method"], "session/prompt");
            let blocks = prompt["params"]["prompt"]
                .as_array()
                .expect("prompt blocks");
            assert_eq!(blocks.len(), 2);
            assert_eq!(blocks[0]["type"], "text");
            assert_eq!(blocks[1]["type"], "image");
            assert_eq!(blocks[1]["mimeType"], "image/png");
            assert_eq!(
                blocks[1]["data"],
                crate::chat_attachments::encode_base64(&png_bytes)
            );
            grok.end_turn(&prompt["id"], json!({})).await;
        };
        let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &plan_ok, &OPENING));
        assert!(stop.is_ok());

        let (mut grok_no_img, mut conn_no_img, mut turn_no_img) =
            start(TurnPermissionPolicy::FullBypass, None, &outside_dir);
        turn_no_img.state.allowed_attachment_roots = vec![att_root.clone()];
        let no_img_agent = async {
            grok_no_img
                .reply(
                    "initialize",
                    json!({
                        "protocolVersion": 1,
                        "agentCapabilities": { "promptCapabilities": { "image": false } }
                    }),
                )
                .await;
            grok_no_img
                .reply("session/new", json!({ "sessionId": "lead" }))
                .await;
            let prompt = grok_no_img.receive().await;
            let blocks = prompt["params"]["prompt"]
                .as_array()
                .expect("prompt blocks");
            assert_eq!(blocks.len(), 1);
            assert_eq!(blocks[0]["type"], "text");
            grok_no_img.end_turn(&prompt["id"], json!({})).await;
        };
        let (_, stop_no_img) = tokio::join!(
            no_img_agent,
            drive(&mut conn_no_img, &mut turn_no_img, &plan_ok, &OPENING)
        );
        assert!(stop_no_img.is_ok());

        let mut bad_paths = vec![outside_png.clone(), fake_png.clone(), oversized_png.clone()];
        #[cfg(unix)]
        let ancestor_secret_png = {
            let link_png = att_dir.join("link.png");
            std::os::unix::fs::symlink(&outside_png, &link_png).expect("symlink");
            bad_paths.push(link_png);

            let rooms_root = att_root.join("rooms");
            let room_dir = rooms_root.join("room-b");
            std::fs::create_dir_all(&room_dir).expect("room dir");
            std::fs::write(room_dir.join("secret-room.png"), png_bytes).expect("room png");
            let ancestor_link = att_root.join("sessions-v2").join("evil-ancestor");
            std::os::unix::fs::symlink(&rooms_root, &ancestor_link).expect("ancestor symlink");
            ancestor_link.join("room-b").join("secret-room.png")
        };
        #[cfg(unix)]
        {
            let ancestor_err = crate::chat_attachments::read_verified_image_attachment(
                &make_att("bad-ancestor", &ancestor_secret_png, Some(1)),
                std::slice::from_ref(&att_root),
            )
            .expect_err("intermediate ancestor symlink must be rejected");
            assert!(
                ancestor_err.contains("traverses a symbolic link"),
                "expected intermediate ancestor symlink error, got: {ancestor_err}"
            );
            bad_paths.push(ancestor_secret_png);
        }
        let empty_root_err = crate::chat_attachments::read_verified_image_attachment(
            &make_att("empty-roots", &valid_png, Some(1)),
            &[],
        )
        .expect_err("empty allowed_roots must fail closed");
        assert!(
            empty_root_err.contains("no allowed"),
            "unexpected error: {empty_root_err}"
        );
        for bad in &bad_paths {
            let err = crate::chat_attachments::read_verified_image_attachment(
                &make_att("bad", bad, Some(1)),
                std::slice::from_ref(&att_root),
            )
            .expect_err("unsafe image must be rejected");
            assert!(!err.is_empty());

            let blocks = build_acp_prompt_blocks(
                "skip unsafe",
                &[make_att("bad-unnumbered", bad, None)],
                true,
                std::slice::from_ref(&att_root),
            )
            .await
            .expect("unnumbered unsafe image is skipped");
            assert_eq!(blocks.len(), 1, "unsafe unnumbered image leaked: {bad:?}");
            assert_eq!(blocks[0]["type"], "text");

            let num_err = build_acp_prompt_blocks(
                "fail closed",
                &[make_att("bad-numbered", bad, Some(1))],
                true,
                std::slice::from_ref(&att_root),
            )
            .await
            .expect_err("numbered unsafe image must fail closed");
            assert!(format!("{num_err:?}").contains("#1"));
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn bot_workspace_write_staged_numbered_image_passes_for_grok_and_agy() {
        let root = std::env::temp_dir().join(format!("af-bww-staged-img-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let src_dir = data_dir.join("chat-attachments").join("bots").join("b1");
        std::fs::create_dir_all(&src_dir).expect("src dir");
        let png_bytes = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 9, 8, 7, 6];
        let src_png = src_dir.join("shot.png");
        std::fs::write(&src_png, png_bytes).expect("write png");
        let att = crate::chat_attachments::SavedChatAttachment {
            id: "staged-1".to_string(),
            name: "shot.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: png_bytes.len(),
            path: src_png,
            is_image: true,
            image_number: Some(1),
        };
        let staged = crate::workspace_isolation::StagedReadOnlyAttachments::stage_for_turn(
            std::slice::from_ref(&att),
            &[],
        )
        .expect("stage")
        .expect("some staged");
        let mut bww_plan = plan(ToolProfile::WriteWorker);
        bww_plan.permission_policy = TurnPermissionPolicy::BotWorkspaceWrite;
        bww_plan.attachments = staged.attachments().to_vec();
        bww_plan.extra_attachment_roots = vec![staged.root_dir().to_path_buf()];

        let roots_without_staging =
            build_allowed_attachment_roots(Some(&data_dir), &plan(ToolProfile::WriteWorker));
        let err_without =
            build_acp_prompt_blocks("check", &bww_plan.attachments, true, &roots_without_staging)
                .await
                .expect_err("staged image without explicit root must be rejected");
        assert!(format!("{err_without:?}").contains("#1"));

        let roots_with_staging = build_allowed_attachment_roots(Some(&data_dir), &bww_plan);
        let blocks =
            build_acp_prompt_blocks("check", &bww_plan.attachments, true, &roots_with_staging)
                .await
                .expect("staged numbered image must be readable with explicit root");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["mimeType"], "image/png");
        assert_eq!(
            blocks[1]["data"],
            crate::chat_attachments::encode_base64(&png_bytes)
        );
        let parent_dirs = collect_attachment_parent_dirs(&bww_plan.attachments);
        assert!(
            parent_dirs.contains(&staged.root_dir().to_path_buf()),
            "parent dir merge must include staged root"
        );
        drop(staged);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn plan_mode_readonly_allows_web_and_refuses_mutating_tools() {
        let dir = std::env::temp_dir().join(format!("af-grok-plan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("workspace");
        for (kind, expected_option) in [
            ("edit", "no"),
            ("delete", "no"),
            ("move", "no"),
            ("execute", "no"),
            ("other", "no"),
            ("fetch", "once"),
            ("web", "once"),
        ] {
            let (_, _, mut turn) = start(TurnPermissionPolicy::ReadOnly, None, &dir);
            turn.asks_user = false;
            turn.state.tool_profile = ToolProfile::ReadOnlyExplorer;
            turn.state.capture_updates = true;
            turn.state.session_id = Some("lead".to_string());
            let target = dir.join("plan-mode-probe.txt").display().to_string();
            let params = json!({
                "sessionId": "lead",
                "toolCall": {
                    "toolCallId": "call-plan",
                    "kind": kind,
                    "title": "attempt tool",
                    "rawInput": { "target_file": target },
                },
                "options": [
                    { "optionId": "once", "kind": "allow_once" },
                    { "optionId": "no", "kind": "reject_once" },
                ],
            });
            let outcome = turn.judge_permission(&json!(1), &params).expect("decided");
            assert_eq!(outcome["optionId"], expected_option, "kind={kind}");
            assert!(
                !dir.join("plan-mode-probe.txt").exists(),
                "plan mode must not create probe file"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(start_paused = true)]
    async fn no_tools_rejects_resume_and_every_permission_request() {
        let (mut grok, mut conn, mut turn) =
            start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        turn.state.tool_profile = ToolProfile::NoTools;
        let mut no_tools_plan = plan(ToolProfile::NoTools);
        no_tools_plan.resume_session_id = Some("lead".to_string());
        let agent = async {
            grok.reply("initialize", json!({ "protocolVersion": 1 }))
                .await;
        };
        let (_, stop) = tokio::join!(agent, drive(&mut conn, &mut turn, &no_tools_plan, &OPENING));
        match stop.err().expect("resume must be refused") {
            Stop::Told(error) => {
                assert_eq!(error.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
            }
            Stop::Agent(other) => panic!("{other:?}"),
        }

        let (mut grok_ur, mut conn_ur, mut turn_ur) = start(
            TurnPermissionPolicy::UnattendedReject,
            None,
            Path::new("/w"),
        );
        let mut plan_ur = plan(ToolProfile::WriteWorker);
        plan_ur.permission_policy = TurnPermissionPolicy::UnattendedReject;
        plan_ur.resume_session_id = Some("lead".to_string());
        let agent_ur = async {
            grok_ur
                .reply("initialize", json!({ "protocolVersion": 1 }))
                .await;
        };
        let (_, stop_ur) = tokio::join!(
            agent_ur,
            drive(&mut conn_ur, &mut turn_ur, &plan_ur, &OPENING)
        );
        match stop_ur
            .err()
            .expect("UnattendedReject resume must be refused")
        {
            Stop::Told(error) => {
                assert_eq!(error.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
            }
            Stop::Agent(other) => panic!("{other:?}"),
        }

        let params = json!({
            "sessionId": "lead",
            "toolCall": { "toolCallId": "t1", "title": "Write", "kind": "edit" },
            "options": [
                { "optionId": "allow", "kind": "allow_once" },
                { "optionId": "deny", "kind": "reject_once" }
            ]
        });

        let (_, _, mut bypass_no_tools) =
            start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        bypass_no_tools.state.tool_profile = ToolProfile::NoTools;
        bypass_no_tools.state.capture_updates = true;
        bypass_no_tools.state.session_id = Some("lead".to_string());
        let outcome = bypass_no_tools
            .judge_permission(&json!(1), &params)
            .expect("must reject immediately");
        assert_eq!(outcome["optionId"], "deny");

        let (_, _, mut bypass) = start(TurnPermissionPolicy::FullBypass, None, Path::new("/w"));
        bypass.asks_user = false;
        bypass.state.tool_profile = ToolProfile::WriteWorker;
        bypass.state.capture_updates = true;
        bypass.state.session_id = Some("lead".to_string());
        for (name, expected) in [("think", "allow"), ("ExitPlanMode", "deny")] {
            let mut request = params.clone();
            request["toolCall"] = json!({
                "toolCallId": "plan", "kind": "think", "name": name, "title": "검토", "rawInput": {}
            });
            let outcome = bypass
                .judge_permission(&json!(4), &request)
                .expect("decided");
            assert_eq!(outcome["optionId"], expected, "{name}");
        }

        let (_, _, mut unattended_turn) = start(
            TurnPermissionPolicy::UnattendedReject,
            None,
            Path::new("/w"),
        );
        unattended_turn.state.tool_profile = ToolProfile::NoTools;
        unattended_turn.state.capture_updates = true;
        unattended_turn.state.session_id = Some("lead".to_string());
        unattended_turn.said.push("Short Title".to_string());
        let outcome = unattended_turn
            .judge_permission(&json!(2), &params)
            .expect("must reject immediately");
        assert_eq!(outcome["optionId"], "deny");
        let err = unattended_turn
            .finish("end_turn")
            .err()
            .expect("denied tool must fail UnattendedReject turn even with answer text");
        assert_eq!(err.code, "tool_denied");

        let (_, _, mut assistant_turn) =
            start(TurnPermissionPolicy::ReadOnly, None, Path::new("/w"));
        assistant_turn.state.tool_profile = ToolProfile::NoTools;
        assistant_turn.state.capture_updates = true;
        assistant_turn.state.session_id = Some("lead".to_string());
        assistant_turn.said.push("Assistant reply".to_string());
        let outcome = assistant_turn
            .judge_permission(&json!(3), &params)
            .expect("must reject immediately");
        assert_eq!(outcome["optionId"], "deny");
        let Ok(output) = assistant_turn.finish("end_turn") else {
            panic!("NoTools + ReadOnly assistant turn with answer must keep reply");
        };
        assert!(
            output.parsed.text.contains("Assistant reply"),
            "{}",
            output.parsed.text
        );
        assert!(
            output
                .parsed
                .text
                .contains("이 대화의 권한으로 쓸 수 없어 실행하지 않은 도구: Write"),
            "{}",
            output.parsed.text
        );
    }
}
