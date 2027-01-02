use std::collections::{HashMap, HashSet};

use af_desk_db::conversation_quotes::ConversationWindow;
use af_desk_db::pm_swarm::work::has_untruncated_work_result;
use af_desk_db::{
    COMPOSITION_CHANGED, DbError, PAUSED_BY_BUDGET, PAUSED_BY_INTERRUPT, PAUSED_BY_USER,
    PmAnswerSummary, PmWorkTask, START_FAILED, SliceState, WorkCompletion, WorkRequestPhase,
    WorkSessionNotes,
};
use af_protocol::FactoryWorkerRefusal;
use serde_json::{Value, json};

use super::pm_work_block::WorkBlock;
use crate::providers::SupportedProvider;
use crate::providers::live_progress::{NormalizedTodoStatus, parse_persisted_todo_entries};
use crate::session_team::TeamSight;

pub const WORK_TASKS_SCHEMA: &str = "desk-work-tasks/1";

const TEAM_TOKEN_STEP: i64 = 10_000;
const MAX_ACTIVITY_CHARS: usize = 200;
const MAX_DIRECT_MESSAGES: usize = 8;
const MAX_DIRECT_CHARS: usize = 2_000;
pub const PROVIDER_MCP_UNSUPPORTED: &str = "provider_mcp_unsupported";
const WORKFLOW_REFUSED: &str = "작업 흐름 파일이 바뀌어 시작하지 않았어요. 파일을 되돌리고 다시 시도해 주세요. 바꾼 흐름을 쓰려면 PM에게 새 계획을 내 달라고 하고 승인해 주세요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    NeedsYou,
    Blocked(Option<WorkBlock>),
    Unknown,
    Failed,
    Refused,
    Cancelled,
    Done,
}

impl RunStatus {
    pub fn is_blocked(&self) -> bool {
        matches!(self, Self::Blocked(_))
    }

    pub fn block(&self) -> Option<&WorkBlock> {
        match self {
            Self::Blocked(Some(block)) => Some(block),
            _ => None,
        }
    }

    fn over_reason(&self) -> Option<&'static str> {
        match self {
            Self::Failed => Some("run_failed"),
            Self::Refused => Some("start_failed"),
            Self::Cancelled => Some("cancelled"),
            Self::Running | Self::NeedsYou | Self::Blocked(_) | Self::Unknown | Self::Done => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvidence {
    Found(String),
    Absent { refusal: Option<String> },
    Unclear,
}

impl RunEvidence {
    pub fn run_id(&self) -> Option<&str> {
        match self {
            Self::Found(run_id) => Some(run_id),
            Self::Absent { .. } | Self::Unclear => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFacts {
    pub status: RunStatus,
    pub board_paused: Option<bool>,
    pub board_notices: Vec<(&'static str, String)>,
    pub evidence: RunEvidence,
    pub changed_files: Option<usize>,
    pub activity: Option<String>,
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkTeams {
    pub pm: TeamSight,
    pub by_session: HashMap<String, TeamSight>,
}

pub struct WorkSnapshot {
    pub parent_archived: bool,
    pub session_id: String,
    pub project_id: String,
    pub tasks: Vec<PmWorkTask>,
    pub notes: HashMap<String, WorkSessionNotes>,
    pub session_providers: HashMap<String, String>,
    pub provider_refusals: HashMap<String, FactoryWorkerRefusal>,
    pub read_only_blocked_providers: HashSet<String>,
    pub runs: HashMap<String, RunFacts>,
    pub board_read_epoch: Option<i64>,
    pub blocks: HashMap<String, WorkBlock>,
    pub answers: PmAnswerSummary,
    pub teams: WorkTeams,
    pub waiting_teams: HashSet<String>,
    pub estop: bool,
    pub estop_epoch: i64,
    pub host_hold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkStatus {
    NotStarted,
    Waiting,
    Running,
    NeedsReview,
    Paused,
    Failed,
    Done,
}

impl WorkStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::NeedsReview => "needs_review",
            Self::Paused => "paused",
            Self::Failed => "failed",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteHold {
    Answer,
    Run,
}

pub(super) struct Standing {
    pub(super) status: WorkStatus,
    pub(super) reason: Option<String>,
}

impl Standing {
    fn new(status: WorkStatus, reason: &str) -> Self {
        Self {
            status,
            reason: Some(reason.to_string()),
        }
    }

    fn plain(status: WorkStatus) -> Self {
        Self {
            status,
            reason: None,
        }
    }

    fn is(&self, status: WorkStatus, reason: &str) -> bool {
        self.status == status && self.reason.as_deref() == Some(reason)
    }
}

pub fn needs_provider_check(task: &PmWorkTask) -> bool {
    task.plan_approved
        && !task.is_accepted()
        && task.slice.state != SliceState::Withdrawn
        && !task.has_active_turn()
        && task.request.is_none()
        && (task.slice.state == SliceState::Approved
            || (task.runs_in_session() && task.session_id.is_some()))
}

impl WorkSnapshot {
    pub fn missing_full_result_refs<'a>(&'a self, task: &'a PmWorkTask) -> Vec<&'a str> {
        if !task.runs_in_session() || self.is_done(task) || self.is_over(task) {
            return Vec::new();
        }
        task.requires_full_results
            .iter()
            .map(String::as_str)
            .filter(|needed| {
                !self.tasks.iter().any(|other| {
                    other.slice.plan_id == task.slice.plan_id
                        && other.slice.project_id == task.slice.project_id
                        && other.slice.plan_sha == task.slice.plan_sha
                        && other.slice_ref == *needed
                        && has_untruncated_work_result(other)
                })
            })
            .collect()
    }

    pub fn has_unmet_dependency(&self, task: &PmWorkTask) -> bool {
        (task.slice.state == SliceState::Approved && !self.waiting_for(task).is_empty())
            || !self.missing_full_result_refs(task).is_empty()
    }

    pub(super) fn run(&self, task: &PmWorkTask) -> Option<&RunFacts> {
        self.runs.get(&task.slice.slice_id)
    }

    pub fn run_id<'a>(&'a self, task: &'a PmWorkTask) -> Option<&'a str> {
        self.run(task)
            .and_then(|run| run.evidence.run_id())
            .or(task.slice.af_run_id.as_deref())
    }

    fn block(&self, task: &PmWorkTask, standing: &Standing) -> Option<&WorkBlock> {
        self.blocks
            .get(&task.slice.slice_id)
            .or_else(|| self.run(task).and_then(|run| run.status.block()))
            .filter(|block| standing.is(WorkStatus::NeedsReview, block.reason))
    }

    pub fn is_done(&self, task: &PmWorkTask) -> bool {
        if task.runs_in_session() {
            task.is_accepted()
        } else {
            self.run(task)
                .is_some_and(|run| run.status == RunStatus::Done)
        }
    }

    pub fn done_checks(&self) -> Vec<String> {
        self.tasks
            .iter()
            .filter(|task| !task.runs_in_session() && self.is_done(task))
            .map(|task| task.slice.slice_id.clone())
            .collect()
    }

    pub fn waiting_for<'a>(&'a self, task: &'a PmWorkTask) -> Vec<&'a PmWorkTask> {
        let check_full = task.runs_in_session() && !self.is_done(task) && !self.is_over(task);
        let required = &task.requires_full_results;
        self.tasks
            .iter()
            .filter(|other| {
                other.slice.plan_id == task.slice.plan_id
                    && other.slice.project_id == task.slice.project_id
                    && other.slice.plan_sha == task.slice.plan_sha
                    && task.depends_on.contains(&other.slice_ref)
                    && (!self.is_done(other)
                        || (check_full
                            && required.iter().any(|needed| needed == &other.slice_ref)
                            && !has_untruncated_work_result(other)))
            })
            .collect()
    }

    pub fn for_delete(
        tasks: Vec<PmWorkTask>,
        runs: HashMap<String, RunFacts>,
        estop: bool,
        estop_epoch: i64,
    ) -> Self {
        Self {
            parent_archived: false,
            session_id: String::new(),
            project_id: String::new(),
            tasks,
            notes: HashMap::new(),
            session_providers: HashMap::new(),
            provider_refusals: HashMap::new(),
            read_only_blocked_providers: HashSet::new(),
            runs,
            board_read_epoch: None,
            blocks: HashMap::new(),
            answers: PmAnswerSummary::default(),
            teams: WorkTeams::default(),
            waiting_teams: HashSet::new(),
            estop,
            estop_epoch,
            host_hold: false,
        }
    }

    pub fn for_past_attempt(&self, task: PmWorkTask, runs: HashMap<String, RunFacts>) -> Self {
        let estop_epoch = task.slice.authorized_estop_epoch;
        let mut session_providers = HashMap::new();
        if let Some(provider) = self.session_providers.get(&task.slice.slice_id) {
            session_providers.insert(task.slice.slice_id.clone(), provider.clone());
        }
        let mut notes = HashMap::new();
        if let Some((session_id, known)) = task
            .session_id
            .as_ref()
            .and_then(|id| self.notes.get_key_value(id))
        {
            notes.insert(session_id.clone(), known.clone());
        }
        Self {
            parent_archived: self.parent_archived,
            session_id: self.session_id.clone(),
            project_id: self.project_id.clone(),
            tasks: vec![task],
            notes,
            session_providers,
            provider_refusals: HashMap::new(),
            read_only_blocked_providers: self.read_only_blocked_providers.clone(),
            runs,
            board_read_epoch: None,
            blocks: HashMap::new(),
            answers: PmAnswerSummary::default(),
            teams: WorkTeams::default(),
            waiting_teams: HashSet::new(),
            estop: false,
            estop_epoch,
            host_hold: false,
        }
    }

    pub fn delete_hold(&self, own_task: Option<&str>) -> Option<DeleteHold> {
        let mut holding = self.tasks.iter().filter(|task| {
            own_task.is_none_or(|own| own == task.slice.slice_id) && self.is_unfinished(task)
        });
        let first = holding.next()?;
        let answers = |task: &PmWorkTask| {
            task.runs_in_session() || self.standing(task).status == WorkStatus::Paused
        };
        if answers(first) || holding.any(answers) {
            Some(DeleteHold::Answer)
        } else {
            Some(DeleteHold::Run)
        }
    }

    pub fn is_unfinished(&self, task: &PmWorkTask) -> bool {
        !matches!(
            self.standing(task).status,
            WorkStatus::Done | WorkStatus::NotStarted
        ) && !self.is_over(task)
    }

    pub(super) fn was_cancelled(&self, task: &PmWorkTask) -> bool {
        (task.slice.state == SliceState::Withdrawn && !task.is_start_refused())
            || self
                .run(task)
                .is_some_and(|run| run.status == RunStatus::Cancelled)
    }

    pub fn is_over(&self, task: &PmWorkTask) -> bool {
        self.over_reason(task).is_some()
    }

    fn over_reason(&self, task: &PmWorkTask) -> Option<&'static str> {
        if task.slice.state == SliceState::Withdrawn {
            return Some(if task.is_start_refused() {
                START_FAILED
            } else {
                "withdrawn"
            });
        }
        self.run(task).and_then(|run| run.status.over_reason())
    }

    pub fn holds_epoch(&self, task: &PmWorkTask) -> bool {
        !self.estop && task.slice.authorized_estop_epoch == self.estop_epoch
    }

    pub(super) fn standing(&self, task: &PmWorkTask) -> Standing {
        if self.is_done(task) {
            return Standing::plain(WorkStatus::Done);
        }
        if let Some(reason) = self.over_reason(task) {
            return Standing::new(WorkStatus::Failed, reason);
        }
        if !task.plan_approved {
            return Standing::new(WorkStatus::NotStarted, "plan_not_approved");
        }
        if let Some(request) = task.open_request() {
            return Standing::new(WorkStatus::NeedsReview, request.request_type.as_str());
        }
        if let Some(paused) = self.paused(task) {
            return paused;
        }
        if task.runs_in_session() {
            self.session_standing(task)
        } else {
            self.run_standing(task)
        }
    }

    fn paused(&self, task: &PmWorkTask) -> Option<Standing> {
        let pause = task.pause();
        if pause == Some(PAUSED_BY_USER) {
            return Some(Standing::new(WorkStatus::Paused, PAUSED_BY_USER));
        }
        let waits_for_host = task.runs_in_session() || task.slice.state == SliceState::Approved;
        if self.estop || (waits_for_host && !task.has_active_turn() && !self.holds_epoch(task)) {
            return Some(Standing::new(WorkStatus::Paused, "estop"));
        }
        if pause == Some(PAUSED_BY_BUDGET) {
            return Some(Standing::new(WorkStatus::Paused, PAUSED_BY_BUDGET));
        }
        let waits_for_teams = task
            .session_id
            .as_ref()
            .is_some_and(|session_id| self.waiting_teams.contains(session_id));
        if waits_for_teams {
            return Some(Standing::new(WorkStatus::Waiting, "slot"));
        }
        if let Some(reason) = pause {
            return Some(Standing::new(WorkStatus::Paused, reason));
        }
        (!task.runs_in_session()
            && self
                .run(task)
                .is_some_and(|run| run.board_paused == Some(true)))
        .then(|| Standing::new(WorkStatus::Paused, PAUSED_BY_USER))
    }

    fn queued(&self, task: &PmWorkTask) -> Standing {
        if self.has_unmet_dependency(task) {
            Standing::new(WorkStatus::Waiting, "dependency")
        } else if self.host_hold {
            Standing::new(WorkStatus::Waiting, "host_hold")
        } else if let Some(block) = self.blocks.get(&task.slice.slice_id) {
            Standing::new(WorkStatus::NeedsReview, block.reason)
        } else {
            Standing::new(WorkStatus::Waiting, "slot")
        }
    }

    fn is_sending(task: &PmWorkTask) -> bool {
        task.request
            .as_ref()
            .is_some_and(|request| request.phase != WorkRequestPhase::Open)
    }

    fn effective_provider<'a>(&'a self, task: &'a PmWorkTask) -> &'a str {
        if task.runs_in_session() {
            self.session_providers
                .get(&task.slice.slice_id)
                .map(String::as_str)
                .unwrap_or(&task.slice.pinned_provider)
        } else {
            &task.slice.pinned_provider
        }
    }

    pub fn lacks_session_mcp(&self, task: &PmWorkTask) -> bool {
        needs_provider_check(task)
            && task.runs_in_session()
            && !self.is_done(task)
            && !self.is_over(task)
            && !self.provider_refusals.contains_key(&task.slice.slice_id)
            && self.session_lacks_mcp(task)
    }

    pub fn is_mcp_unsupported(&self, task: &PmWorkTask) -> bool {
        if !self.lacks_session_mcp(task) {
            return false;
        }
        if task.session_id.is_some() {
            return true;
        }
        (task.outbox.is_empty() || task.failure_code.is_none())
            && task.slice.state == SliceState::Approved
            && !self.has_unmet_dependency(task)
    }

    pub fn can_resume_task(&self, task: &PmWorkTask) -> bool {
        let standing = self.standing(task);
        self.can_resume_standing(task, &standing)
    }

    fn session_lacks_mcp(&self, task: &PmWorkTask) -> bool {
        SupportedProvider::from_id(self.effective_provider(task)).is_ok_and(|provider| {
            (!task.is_team_command() && !provider.supports_session_work_tools_mcp())
                || self.read_only_blocked_providers.contains(provider.id())
        })
    }

    fn can_resume_standing(&self, task: &PmWorkTask, standing: &Standing) -> bool {
        !self.parent_archived
            && !self.provider_refusals.contains_key(&task.slice.slice_id)
            && !self.is_mcp_unsupported(task)
            && !self.lacks_session_mcp(task)
            && !self.run(task).is_some_and(|run| run.status.is_blocked())
            && self.is_unfinished(task)
            && !self.estop
            && self.missing_full_result_refs(task).is_empty()
            && (matches!(standing.status, WorkStatus::Paused | WorkStatus::Failed)
                || standing.is(WorkStatus::NeedsReview, "no_result"))
    }

    fn session_standing(&self, task: &PmWorkTask) -> Standing {
        if task.has_active_turn() || Self::is_sending(task) {
            return Standing::plain(WorkStatus::Running);
        }
        if let (false, Some(code)) = (task.outbox.is_empty(), task.failure_code.as_deref()) {
            return Standing::new(WorkStatus::Failed, code);
        }
        if task.session_id.is_none() || !task.outbox.is_empty() {
            if let Some(refusal) = self.provider_refusals.get(&task.slice.slice_id) {
                return Standing::new(WorkStatus::Paused, &refusal.code);
            }
            if self.has_unmet_dependency(task) {
                return Standing::new(WorkStatus::Waiting, "dependency");
            }
            if (task.session_id.is_some() || task.slice.state == SliceState::Approved)
                && self.session_lacks_mcp(task)
            {
                return Standing::new(WorkStatus::NeedsReview, PROVIDER_MCP_UNSUPPORTED);
            }
            return self.queued(task);
        }
        match task.turn.as_ref().map(|turn| turn.status.as_str()) {
            Some("completed") => Standing::new(
                WorkStatus::NeedsReview,
                if self.session_lacks_mcp(task) {
                    PROVIDER_MCP_UNSUPPORTED
                } else {
                    "no_result"
                },
            ),
            Some("interrupted") => Standing::new(WorkStatus::Paused, PAUSED_BY_INTERRUPT),
            Some(_) => Standing::new(WorkStatus::Failed, "turn_failed"),
            None => {
                if let Some(refusal) = self.provider_refusals.get(&task.slice.slice_id) {
                    Standing::new(WorkStatus::Paused, &refusal.code)
                } else if self.has_unmet_dependency(task) {
                    Standing::new(WorkStatus::Waiting, "dependency")
                } else if self.session_lacks_mcp(task) {
                    Standing::new(WorkStatus::NeedsReview, PROVIDER_MCP_UNSUPPORTED)
                } else {
                    self.queued(task)
                }
            }
        }
    }

    fn run_standing(&self, task: &PmWorkTask) -> Standing {
        match (task.slice.state, self.run(task).map(|run| &run.status)) {
            (SliceState::Approved, _) => match self.provider_refusals.get(&task.slice.slice_id) {
                Some(refusal) => Standing::new(WorkStatus::Paused, &refusal.code),
                None => self.queued(task),
            },
            (_, Some(RunStatus::NeedsYou)) => {
                Standing::new(WorkStatus::NeedsReview, "run_needs_you")
            }
            (_, Some(RunStatus::Blocked(Some(block)))) => {
                Standing::new(WorkStatus::NeedsReview, block.reason)
            }
            (_, Some(RunStatus::Blocked(None))) => {
                Standing::new(WorkStatus::NeedsReview, "run_blocked")
            }
            (_, Some(RunStatus::Unknown)) | (SliceState::Unknown, None) => {
                Standing::new(WorkStatus::NeedsReview, "start_unknown")
            }
            _ => match self.blocks.get(&task.slice.slice_id) {
                Some(block) => Standing::new(WorkStatus::NeedsReview, block.reason),
                None => Standing::plain(WorkStatus::Running),
            },
        }
    }

    pub(super) fn activity(&self, task: &PmWorkTask, standing: &Standing) -> Option<String> {
        if let Some(request) = &task.request {
            return one_line(&request.title);
        }
        if let Some(result) = &task.result {
            return result
                .pointer("/choice/title")
                .or_else(|| result.get("title"))
                .and_then(Value::as_str)
                .and_then(one_line);
        }
        if let Some(refusal) = self.provider_refusals.get(&task.slice.slice_id)
            && standing.is(WorkStatus::Paused, &refusal.code)
        {
            return one_line(&refusal.message);
        }
        if let Some(block) = self.block(task, standing) {
            return one_line(&block.text);
        }
        if !task.runs_in_session() {
            if task.is_start_refused() {
                return start_refusal_text(task);
            }
            return self
                .run(task)
                .and_then(|run| run.activity.as_deref())
                .and_then(one_line);
        }
        let notes = self.notes.get(task.session_id.as_deref()?)?;
        if standing.is(WorkStatus::Failed, "turn_failed") {
            return notes.last_error.as_deref().and_then(one_line);
        }
        let current_todo = (standing.status == WorkStatus::Running)
            .then(|| {
                parse_persisted_todo_entries(notes.todo_list.as_ref()?)
                    .into_iter()
                    .find(|entry| entry.status == NormalizedTodoStatus::InProgress)
                    .and_then(|entry| one_line(&entry.text))
            })
            .flatten();
        current_todo.or_else(|| notes.last_text.as_deref().and_then(one_line))
    }

    fn todo(&self, task: &PmWorkTask) -> Value {
        let entries = task
            .session_id
            .as_ref()
            .and_then(|id| self.notes.get(id))
            .and_then(|notes| notes.todo_list.as_ref())
            .map(parse_persisted_todo_entries)
            .unwrap_or_default();
        if entries.is_empty() {
            return Value::Null;
        }
        let done = entries
            .iter()
            .filter(|entry| entry.status == NormalizedTodoStatus::Completed)
            .count();
        json!({ "done": done, "total": entries.len() })
    }

    fn team(&self, task: &PmWorkTask) -> Option<&TeamSight> {
        self.teams.by_session.get(task.session_id.as_deref()?)
    }

    pub fn team_members_json(&self, task: &PmWorkTask) -> Value {
        self.team(task)
            .map_or_else(|| json!([]), TeamSight::members_json)
    }

    fn unobserved(&self, task: &PmWorkTask) -> Vec<&'static str> {
        let has_hidden_team = self.team(task).is_some_and(TeamSight::is_hidden);
        let has_uncounted_files = !task.runs_in_session()
            && self.run(task).is_some_and(|run| {
                run.changed_files.is_none() && matches!(run.evidence, RunEvidence::Found(_))
            });
        [
            (has_hidden_team, "children"),
            (has_uncounted_files, "changedFiles"),
        ]
        .into_iter()
        .filter_map(|(is_hidden, name)| is_hidden.then_some(name))
        .collect()
    }

    pub(super) fn times(
        &self,
        task: &PmWorkTask,
        standing: &Standing,
    ) -> (Option<String>, Option<String>) {
        if !task.runs_in_session() {
            return (
                task.started_at.clone(),
                self.run(task).and_then(|run| run.ended_at.clone()),
            );
        }
        let started = task.turn.as_ref().map(|turn| turn.first_started_at.clone());
        let ended = match standing.status {
            WorkStatus::Done => task.accepted_at.clone(),
            WorkStatus::Failed => task
                .turn
                .as_ref()
                .and_then(|turn| turn.completed_at.clone()),
            _ => None,
        };
        (started, ended)
    }

    fn task_json(&self, task: &PmWorkTask) -> Value {
        let standing = self.standing(task);
        let (started_at, ended_at) = self.times(task, &standing);
        let unfinished = self.is_unfinished(task);
        let can_pause = unfinished
            && !self.provider_refusals.contains_key(&task.slice.slice_id)
            && !self.run(task).is_some_and(|run| run.status.is_blocked())
            && !matches!(standing.status, WorkStatus::Paused | WorkStatus::Failed)
            && !standing.is(WorkStatus::NeedsReview, "no_result")
            && !standing.is(WorkStatus::NeedsReview, PROVIDER_MCP_UNSUPPORTED)
            && !standing.is(WorkStatus::NeedsReview, "start_unknown")
            && !standing.is(WorkStatus::NeedsReview, "run_blocked");
        let can_resume = self.can_resume_standing(task, &standing);
        let mut waiting_for: Vec<Value> = self
            .waiting_for(task)
            .iter()
            .map(|other| {
                json!({
                    "ref": other.slice_ref,
                    "title": other.title.as_deref().unwrap_or(&other.slice_ref),
                })
            })
            .collect();
        for missing in self.missing_full_result_refs(task) {
            if !waiting_for.iter().any(|item| item["ref"] == missing) {
                waiting_for.push(json!({
                    "ref": missing,
                    "title": missing,
                }));
            }
        }
        json!({
            "id": task.slice.slice_id,
            "ref": task.slice_ref,
            "batchId": task.slice.plan_id,
            "kind": task.kind,
            "title": task.title.as_deref().unwrap_or(&task.slice_ref),
            "status": standing.status.as_str(),
            "reason": standing.reason,
            "activity": self.activity(task, &standing),
            "completion": task.completion,
            "waitingFor": waiting_for,
            "todo": self.todo(task),
            "provider": task.slice.pinned_provider,
            "model": task.slice.pinned_model,
            "effort": task.slice.pinned_effort,
            "attempt": task.attempt + 1,
            "sessionId": task.session_id,
            "runId": self.run_id(task),
            "changedFiles": match task.completion {
                WorkCompletion::Checks => self.run(task).and_then(|run| run.changed_files),
                WorkCompletion::HumanChoice | WorkCompletion::HumanApproval => Some(0),
            },
            "children": self.team(task).map(TeamSight::children_json),
            "team": self.team(task).map(TeamSight::team_json),
            "unobserved": self.unobserved(task),
            "startedAt": started_at,
            "endedAt": ended_at,
            "canPause": can_pause,
            "canResume": can_resume,
            "unblock": self.block(task, &standing).and_then(|block| block.unblock),
            "request": task.open_request().map(|request| json!({
                "id": request.id,
                "type": request.request_type,
                "sessionId": task.session_id,
                "title": request.title,
                "options": request.options,
                "createdAt": request.created_at,
            })),
        })
    }

    pub fn to_json(&self, now: chrono::DateTime<chrono::Utc>) -> Value {
        let mut tasks: Vec<Value> = self.tasks.iter().map(|task| self.task_json(task)).collect();
        let pm = json!({
            "answerCount": self.answers.count,
            "latestAnswerAt": self.answers.latest_at,
            "children": self.teams.pm.children_json(),
            "team": self.teams.pm.team_json(),
            "unobserved": if self.teams.pm.is_hidden() { vec!["children"] } else { Vec::new() },
        });
        let mut content = json!([self.session_id, self.project_id, pm, tasks]);
        round_team_tokens(&mut content[2]);
        for task in content[3].as_array_mut().into_iter().flatten() {
            round_team_tokens(task);
        }
        let revision = revision_of(&content);
        for task in &mut tasks {
            set_elapsed(task, now);
        }
        json!({
            "schema": WORK_TASKS_SCHEMA,
            "sessionId": self.session_id,
            "projectId": self.project_id,
            "revision": revision,
            "pm": pm,
            "tasks": tasks,
        })
    }

    pub fn one_task_json(
        &self,
        task_id: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<Value> {
        let task = self
            .tasks
            .iter()
            .find(|task| task.slice.slice_id == task_id)?;
        let mut value = self.task_json(task);
        set_elapsed(&mut value, now);
        Some(value)
    }

    pub(super) fn status_line(&self, task: &PmWorkTask, standing: &Standing) -> String {
        let mut line = format!(
            "- {} [{}] status={}",
            one_line(task.title.as_deref().unwrap_or(&task.slice_ref)).unwrap_or_default(),
            task.slice_ref,
            standing.status.as_str()
        );
        if let Some(reason) = &standing.reason {
            line.push_str(&format!(" reason={reason}"));
        }
        if let Some(activity) = self.activity(task, standing) {
            line.push_str(&format!(" now=\"{activity}\""));
        }
        if let Some(team) = self.team(task).and_then(TeamSight::line) {
            line.push_str(&format!(" {team}"));
        }
        line
    }

    pub fn digest(
        &self,
        owner_messages: impl Fn(&str, usize) -> Result<ConversationWindow, DbError>,
    ) -> Vec<String> {
        let own_team = self
            .teams
            .pm
            .line()
            .map(|team| format!("- this conversation: {team}"));
        let tasks = self.tasks.iter().map(|task| {
            let mut line = self.status_line(task, &self.standing(task));
            if self.board_read_epoch.is_some()
                && let Some(facts) = self.runs.get(&task.slice.slice_id)
            {
                for (label, _) in &facts.board_notices {
                    line.push_str(&format!(" board={label}"));
                }
            }
            if let (Some(_), Some(session)) = (&task.owner_message, &task.session_id) {
                let messages = owner_messages(session, MAX_DIRECT_MESSAGES).unwrap_or_default();
                append_direct_messages(&mut line, messages);
            }
            line
        });
        own_team.into_iter().chain(tasks).collect()
    }
}

fn append_direct_messages(line: &mut String, window: ConversationWindow) {
    let mut remaining = MAX_DIRECT_CHARS;
    let mut recent = Vec::new();
    let mut incomplete = window.omitted || window.messages.is_empty();
    for message in window.messages {
        let text = af_redact::redact_sensitive_text_untruncated(&message.text);
        let len = text.chars().count();
        if len > remaining {
            incomplete = true;
            if recent.is_empty() {
                let head = MAX_DIRECT_CHARS / 2;
                let tail = MAX_DIRECT_CHARS - head - 1;
                let mut excerpt = text.chars().take(head).collect::<String>();
                excerpt.push('…');
                excerpt.extend(text.chars().skip(len - tail));
                recent.push(excerpt);
            }
            break;
        }
        incomplete |= text.trim().is_empty();
        remaining -= len;
        recent.push(text);
    }
    if incomplete {
        line.push_str(" owner_messages_incomplete=true");
    }
    for text in recent.iter().rev() {
        line.push_str(&format!(" owner_said_in_task={}", json!(text)));
    }
}

fn set_elapsed(task: &mut Value, now: chrono::DateTime<chrono::Utc>) {
    let at = |key: &str| {
        task[key]
            .as_str()
            .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
            .map(|at| at.with_timezone(&chrono::Utc))
    };
    let elapsed = at("startedAt").map(|started| {
        (at("endedAt").unwrap_or(now) - started)
            .num_milliseconds()
            .max(0)
    });
    task["elapsedMs"] = json!(elapsed);
}

fn round_team_tokens(holder: &mut Value) {
    if let Some(used) = holder["team"]["usedTokens"].as_i64() {
        holder["team"]["usedTokens"] = json!(used / TEAM_TOKEN_STEP);
    }
}

pub(super) fn revision_of(content: &Value) -> String {
    af_redact::sha256_hex(content.to_string().as_bytes())[..16].to_string()
}

fn start_refusal_text(task: &PmWorkTask) -> Option<String> {
    let code = task.failure_code.as_deref()?;
    if code == COMPOSITION_CHANGED {
        return one_line(WORKFLOW_REFUSED);
    }
    let detail = task.failure_detail.as_deref().and_then(one_line);
    one_line(&match detail {
        Some(detail) => format!("시작을 거절했어요({code}): {detail}"),
        None => format!("시작을 거절했어요({code})"),
    })
}

pub fn one_line(text: &str) -> Option<String> {
    let clean = af_redact::redact_sensitive_text_untruncated(text);
    let line = clean
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|line| !line.is_empty())?;
    if line.chars().count() <= MAX_ACTIVITY_CHARS {
        return Some(line);
    }
    let short: String = line.chars().take(MAX_ACTIVITY_CHARS - 1).collect();
    Some(format!("{short}…"))
}

#[cfg(test)]
#[path = "pm_work_view_tests.rs"]
mod tests;
