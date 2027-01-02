use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_desk_db::pm_swarm::work::agent_facts::{AgentFacts, WorkFacts, WorkSessionFacts};
use af_desk_db::session_team::{
    AgentStatus, SessionTeam, TeamCounts, Teammate, TeammateKind, TeammateState,
};
use af_desk_db::{DbError, DeskDb, PmAnswerSummary, PmWorkTask};
use af_protocol::host_mode::HostMode;
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

use super::pm_work::{BOARD_MAX_AGE, SETTLE_DELAY, WorkSupervisor, WorkTasks, holds_work_tasks};
use super::pm_work_view::{WorkSnapshot, WorkStatus, WorkTeams, one_line, revision_of};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::session_team::{TeamSupport, team_support};

pub const SESSION_AGENTS_SCHEMA: &str = "desk-session-agents/1";

const ENDED_TURN_WINDOW: chrono::Duration = chrono::Duration::minutes(2);
const SUPERSEDED: &str = "superseded";
const CURSOR_SEAL_CHARS: usize = 16;
const RETRY_DELAY: Duration = Duration::from_secs(5);
const MAX_REMEMBERED_REVISIONS: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentScope {
    Active,
    Past,
}

impl AgentScope {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "past" => Some(Self::Past),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Past => "past",
        }
    }

    const fn of(status: AgentStatus) -> Self {
        if status.is_active() {
            Self::Active
        } else {
            Self::Past
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Observation {
    Observed,
    Unsupported,
    Unobservable,
}

impl Observation {
    const fn of(support: TeamSupport) -> Self {
        match support {
            TeamSupport::Observable => Self::Observed,
            TeamSupport::Unsupported => Self::Unsupported,
            TeamSupport::Unobservable => Self::Unobservable,
        }
    }

    const fn is_hidden(self) -> bool {
        match self {
            Self::Observed => false,
            Self::Unsupported | Self::Unobservable => true,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Unsupported => "unsupported",
            Self::Unobservable => "unobservable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HiddenPart {
    Children,
    TaskChildren,
}

impl HiddenPart {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Children => "children",
            Self::TaskChildren => "taskChildren",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgentKind {
    Task,
    Teammate,
}

impl AgentKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Teammate => "teammate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AgentTarget {
    Session {
        session_id: String,
    },
    Run {
        run_id: String,
    },
    Task {
        session_id: String,
        task_id: String,
    },
    Teammate {
        session_id: String,
        thread_id: String,
        turn_id: String,
        item_id: String,
    },
}

impl AgentTarget {
    fn to_json(&self) -> Value {
        match self {
            Self::Session { session_id } => json!({ "type": "session", "sessionId": session_id }),
            Self::Run { run_id } => json!({ "type": "run", "runId": run_id }),
            Self::Task {
                session_id,
                task_id,
            } => json!({ "type": "task", "sessionId": session_id, "taskId": task_id }),
            Self::Teammate {
                session_id,
                thread_id,
                turn_id,
                item_id,
            } => json!({
                "type": "teammate", "sessionId": session_id, "threadId": thread_id,
                "turnId": turn_id, "itemId": item_id,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AgentRow {
    key: String,
    parent_key: Option<String>,
    kind: AgentKind,
    status: AgentStatus,
    title: Option<String>,
    role: Option<String>,
    provider: String,
    model: Option<String>,
    reason: Option<String>,
    detail: Option<String>,
    attempt: Option<u32>,
    started_at: Option<String>,
    ended_at: Option<String>,
    is_hiding_children: bool,
    runs_in: Option<String>,
    target: AgentTarget,
}

impl AgentRow {
    fn to_json(&self) -> Value {
        let unobserved = if self.is_hiding_children {
            vec![HiddenPart::Children.as_str()]
        } else {
            Vec::new()
        };
        json!({
            "key": self.key,
            "parentKey": self.parent_key,
            "kind": self.kind.as_str(),
            "status": self.status.as_str(),
            "title": self.title,
            "role": self.role,
            "provider": self.provider,
            "model": self.model,
            "reason": self.reason,
            "detail": self.detail,
            "attempt": self.attempt,
            "startedAt": self.started_at,
            "endedAt": self.ended_at,
            "unobserved": unobserved,
            "target": self.target.to_json(),
        })
    }

    fn sort_time(&self) -> Option<&str> {
        match AgentScope::of(self.status) {
            AgentScope::Active => self.started_at.as_deref(),
            AgentScope::Past => self.ended_at.as_deref().or(self.started_at.as_deref()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorError {
    Invalid,
    Stale,
}

pub enum AccountView {
    Hidden,
    Owner(HashMap<String, String>),
}

pub struct SessionAgents {
    session_id: String,
    project_id: Option<String>,
    observation: Observation,
    unobserved: Vec<HiddenPart>,
    has_tasks: bool,
    rows: Vec<AgentRow>,
    revision: String,
}

fn counts_json<'a>(rows: impl Iterator<Item = &'a AgentRow>) -> Value {
    let mut counts = TeamCounts::default();
    for row in rows {
        counts.add(row.status);
    }
    let mut value = json!(counts);
    value["active"] = json!(counts.active());
    value["past"] = json!(counts.past());
    value["total"] = json!(counts.active() + counts.past());
    value
}

impl SessionAgents {
    fn new(
        session_id: String,
        project_id: Option<String>,
        observation: Observation,
        unobserved: Vec<HiddenPart>,
        has_tasks: bool,
        mut rows: Vec<AgentRow>,
    ) -> Self {
        rows.sort_by(|a, b| {
            b.sort_time()
                .cmp(&a.sort_time())
                .then_with(|| a.key.cmp(&b.key))
        });
        let names: Vec<&str> = unobserved.iter().map(|part| part.as_str()).collect();
        let shown: Vec<Value> = rows.iter().map(AgentRow::to_json).collect();
        let revision = revision_of(&json!([
            session_id,
            project_id,
            observation.as_str(),
            names,
            shown
        ]));
        Self {
            session_id,
            project_id,
            observation,
            unobserved,
            has_tasks,
            rows,
            revision,
        }
    }

    fn seal(&self, scope: AgentScope, revision: &str, offset: usize) -> String {
        let bound = json!([self.session_id, scope.as_str(), revision, offset]).to_string();
        af_redact::sha256_hex(bound.as_bytes())[..CURSOR_SEAL_CHARS].to_string()
    }

    fn cursor(&self, scope: AgentScope, offset: usize) -> String {
        let seal = self.seal(scope, &self.revision, offset);
        format!("{}.{offset}.{seal}", self.revision)
    }

    fn offset_of(
        &self,
        scope: AgentScope,
        cursor: &str,
        in_scope: usize,
    ) -> Result<usize, CursorError> {
        let parts: Vec<&str> = cursor.split('.').collect();
        let [revision, raw_offset, seal] = parts.as_slice() else {
            return Err(CursorError::Invalid);
        };
        let offset: usize = raw_offset.parse().map_err(|_| CursorError::Invalid)?;
        if *raw_offset != offset.to_string() || self.seal(scope, revision, offset) != *seal {
            return Err(CursorError::Invalid);
        }
        if *revision != self.revision {
            return Err(CursorError::Stale);
        }
        if offset == 0 || offset >= in_scope {
            return Err(CursorError::Invalid);
        }
        Ok(offset)
    }

    pub fn page(
        &self,
        scope: AgentScope,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<AgentPage<'_>, CursorError> {
        let in_scope: Vec<&AgentRow> = self
            .rows
            .iter()
            .filter(|row| AgentScope::of(row.status) == scope)
            .collect();
        let offset = cursor.map_or(Ok(0), |raw| self.offset_of(scope, raw, in_scope.len()))?;
        let rows: Vec<&AgentRow> = in_scope.iter().skip(offset).take(limit).copied().collect();
        let end = offset + rows.len();
        Ok(AgentPage {
            next: (end < in_scope.len()).then(|| self.cursor(scope, end)),
            agents: self,
            scope,
            rows,
        })
    }
}

pub struct AgentPage<'a> {
    agents: &'a SessionAgents,
    scope: AgentScope,
    rows: Vec<&'a AgentRow>,
    next: Option<String>,
}

impl AgentPage<'_> {
    pub fn session_ids(&self) -> HashSet<String> {
        self.rows
            .iter()
            .filter_map(|row| row.runs_in.clone())
            .collect()
    }

    pub fn to_json(&self, accounts: &AccountView) -> Value {
        let items: Vec<Value> = self
            .rows
            .iter()
            .map(|row| {
                let mut item = row.to_json();
                match accounts {
                    AccountView::Hidden => {}
                    AccountView::Owner(labels) => {
                        item["accountLabel"] =
                            json!(row.runs_in.as_ref().and_then(|id| labels.get(id)));
                    }
                }
                item
            })
            .collect();
        let agents = self.agents;
        let counts = match agents.observation {
            Observation::Observed => counts_json(agents.rows.iter()),
            Observation::Unsupported | Observation::Unobservable => Value::Null,
        };
        let is_task = |row: &&AgentRow| row.kind == AgentKind::Task;
        json!({
            "schema": SESSION_AGENTS_SCHEMA,
            "sessionId": agents.session_id,
            "projectId": agents.project_id,
            "scope": self.scope.as_str(),
            "revision": agents.revision,
            "observation": agents.observation.as_str(),
            "unobserved": agents.unobserved.iter().map(|part| part.as_str()).collect::<Vec<_>>(),
            "counts": counts,
            "taskCounts": agents
                .has_tasks
                .then(|| counts_json(agents.rows.iter().filter(is_task))),
            "items": items,
            "nextCursor": self.next,
        })
    }
}

struct TeamView<'a> {
    observation: Observation,
    members: &'a [Teammate],
}

impl<'a> TeamView<'a> {
    fn of(provider: &str, team: &'a SessionTeam) -> Self {
        let observation = Observation::of(team_support(provider));
        let members = match observation {
            Observation::Observed => team.members.as_slice(),
            Observation::Unsupported | Observation::Unobservable => &[],
        };
        Self {
            observation,
            members,
        }
    }
}

fn mate_key(session_id: &str, child_thread_id: &str) -> String {
    format!("thread:{session_id}:{child_thread_id}")
}

fn mate_parent_key(
    session_id: &str,
    mate: &Teammate,
    members: &[Teammate],
    holder: Option<&str>,
) -> Option<String> {
    let mut parent_id = mate.parent_thread_id.as_str();
    for _ in members {
        let Some(parent) = members
            .iter()
            .find(|other| other.child_thread_id == parent_id)
        else {
            break;
        };
        match parent.kind {
            TeammateKind::Member => return Some(mate_key(session_id, parent_id)),
            TeammateKind::Watcher => parent_id = &parent.parent_thread_id,
        }
    }
    holder.map(str::to_string)
}

fn mate_reason(state: TeammateState) -> Option<String> {
    match state {
        TeammateState::Waiting(wait) => Some(wait.as_str().to_string()),
        TeammateState::Declined => Some("declined".to_string()),
        TeammateState::Working
        | TeammateState::Done
        | TeammateState::Failed
        | TeammateState::Cancelled
        | TeammateState::Unconfirmed => None,
    }
}

fn mate_rows(
    session_id: &str,
    provider: &str,
    members: &[Teammate],
    holder: Option<&str>,
) -> Vec<AgentRow> {
    members
        .iter()
        .filter(|mate| mate.kind == TeammateKind::Member)
        .map(|mate| {
            let status = mate.state.agent_status();
            AgentRow {
                key: mate_key(session_id, &mate.child_thread_id),
                parent_key: mate_parent_key(session_id, mate, members, holder),
                kind: AgentKind::Teammate,
                status,
                title: mate.title.clone(),
                role: mate.role.clone(),
                provider: provider.to_string(),
                model: mate.model.clone(),
                reason: mate_reason(mate.state),
                detail: (status == AgentStatus::Failed)
                    .then(|| mate.summary.as_deref().and_then(one_line))
                    .flatten(),
                attempt: None,
                started_at: Some(mate.started_at.clone()),
                ended_at: mate.ended_at.clone(),
                is_hiding_children: false,
                runs_in: Some(session_id.to_string()),
                target: AgentTarget::Teammate {
                    session_id: session_id.to_string(),
                    thread_id: mate.child_thread_id.clone(),
                    turn_id: mate.turn_id.clone(),
                    item_id: mate.item_id.clone(),
                },
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptAge<'a> {
    Latest,
    Earlier { latest_task_id: &'a str },
}

fn task_status(
    snapshot: &WorkSnapshot,
    task: &PmWorkTask,
    status: WorkStatus,
    reason: Option<&str>,
) -> Option<AgentStatus> {
    Some(match status {
        WorkStatus::NotStarted => return None,
        WorkStatus::Waiting => AgentStatus::Waiting,
        WorkStatus::Running => AgentStatus::Running,
        WorkStatus::NeedsReview
            if task.open_request().is_some() || reason == Some("run_needs_you") =>
        {
            AgentStatus::Waiting
        }
        WorkStatus::NeedsReview | WorkStatus::Paused => AgentStatus::Blocked,
        WorkStatus::Done => AgentStatus::Done,
        WorkStatus::Failed if snapshot.was_cancelled(task) => AgentStatus::Cancelled,
        WorkStatus::Failed => AgentStatus::Failed,
    })
}

fn task_key(task: &PmWorkTask) -> String {
    format!(
        "task:{}:{}:{}",
        task.parent_session_id,
        task.slice.slice_id,
        task.attempt + 1
    )
}

struct SeenSession<'a> {
    id: &'a str,
    provider: &'a str,
    is_visible: bool,
    team: TeamView<'a>,
}

enum TaskSession<'a> {
    NotStarted,
    Unreadable,
    Seen(SeenSession<'a>),
}

impl<'a> TaskSession<'a> {
    fn of(task: &'a PmWorkTask, sessions: &'a HashMap<String, WorkSessionFacts>) -> Self {
        let Some(id) = task.session_id.as_deref() else {
            return Self::NotStarted;
        };
        sessions.get(id).map_or(Self::Unreadable, |facts| {
            Self::Seen(SeenSession {
                id,
                provider: &facts.provider,
                is_visible: facts.is_visible,
                team: TeamView::of(&facts.provider, &facts.team),
            })
        })
    }

    const fn observation(&self) -> Observation {
        match self {
            Self::NotStarted => Observation::Observed,
            Self::Unreadable => Observation::Unobservable,
            Self::Seen(session) => session.team.observation,
        }
    }

    const fn seen(&self) -> Option<&SeenSession<'a>> {
        match self {
            Self::NotStarted | Self::Unreadable => None,
            Self::Seen(session) => Some(session),
        }
    }
}

fn task_rows(
    snapshot: &WorkSnapshot,
    task: &PmWorkTask,
    age: AttemptAge<'_>,
    task_session: &TaskSession<'_>,
) -> Vec<AgentRow> {
    let standing = snapshot.standing(task);
    let Some(shown) = task_status(snapshot, task, standing.status, standing.reason.as_deref())
    else {
        return Vec::new();
    };
    let (started_at, mut ended_at) = snapshot.times(task, &standing);
    let (status, reason) = match age {
        AttemptAge::Earlier { .. } if shown.is_active() => {
            let is_settled = task.runs_in_session() && !task.has_active_turn();
            let status = if is_settled {
                let last_turn = task.turn.as_ref();
                ended_at = ended_at.or_else(|| last_turn?.completed_at.clone());
                AgentStatus::Cancelled
            } else {
                AgentStatus::Unconfirmed
            };
            (status, Some(SUPERSEDED.to_string()))
        }
        AttemptAge::Earlier { .. } | AttemptAge::Latest => (shown, standing.reason.clone()),
    };
    let detail = match status {
        AgentStatus::Waiting | AgentStatus::Blocked | AgentStatus::Failed => {
            snapshot.activity(task, &standing)
        }
        AgentStatus::Running
        | AgentStatus::Done
        | AgentStatus::Cancelled
        | AgentStatus::Unconfirmed => None,
    };
    let session = task_session.seen();
    let open_session = session.filter(|session| session.is_visible);
    let target = match (open_session, snapshot.run_id(task)) {
        (Some(session), _) => AgentTarget::Session {
            session_id: session.id.to_string(),
        },
        (None, Some(run_id)) => AgentTarget::Run {
            run_id: run_id.to_string(),
        },
        (None, None) => AgentTarget::Task {
            session_id: task.parent_session_id.clone(),
            task_id: match age {
                AttemptAge::Latest => task.slice.slice_id.clone(),
                AttemptAge::Earlier { latest_task_id } => latest_task_id.to_string(),
            },
        },
    };
    let key = task_key(task);
    let mates = session
        .map(|session| {
            mate_rows(
                session.id,
                session.provider,
                session.team.members,
                Some(&key),
            )
        })
        .unwrap_or_default();
    let row = AgentRow {
        key,
        parent_key: None,
        kind: AgentKind::Task,
        status,
        title: Some(task.title.clone().unwrap_or_else(|| task.slice_ref.clone())),
        role: task.kind.clone(),
        provider: session
            .map_or(task.slice.pinned_provider.as_str(), |session| {
                session.provider
            })
            .to_string(),
        model: Some(task.slice.pinned_model.clone()),
        reason,
        detail,
        attempt: Some(task.attempt + 1),
        started_at,
        ended_at,
        is_hiding_children: task_session.observation().is_hidden(),
        runs_in: session.map(|session| session.id.to_string()),
        target,
    };
    std::iter::once(row).chain(mates).collect()
}

fn board_of(
    session_id: &str,
    project_id: &str,
    work: &WorkFacts,
    host_hold: bool,
    parent_archived: bool,
) -> WorkSnapshot {
    WorkSnapshot {
        parent_archived,
        session_id: session_id.to_string(),
        project_id: project_id.to_string(),
        tasks: work.tasks.clone(),
        notes: work
            .sessions
            .iter()
            .map(|(id, facts)| (id.clone(), facts.notes.clone()))
            .collect(),
        session_providers: work
            .tasks
            .iter()
            .chain(work.earlier.iter().map(|prior| &prior.task))
            .filter_map(|task| {
                let facts = work.sessions.get(task.session_id.as_deref()?)?;
                Some((task.slice.slice_id.clone(), facts.provider.clone()))
            })
            .collect(),
        provider_refusals: HashMap::new(),
        read_only_blocked_providers: HashSet::new(),
        runs: HashMap::new(),
        board_read_epoch: None,
        blocks: HashMap::new(),
        answers: PmAnswerSummary::default(),
        teams: WorkTeams::default(),
        waiting_teams: work
            .sessions
            .iter()
            .filter(|(_, facts)| facts.waits_for_team_slot)
            .map(|(id, _)| id.clone())
            .collect(),
        estop: work.estop,
        estop_epoch: work.estop_epoch,
        host_hold,
    }
}

fn read_facts(db: &DeskDb, data_dir: &Path, session_id: &str) -> Result<AgentFacts, DbError> {
    let has_work_tasks = crate::capability::pm_work_tasks_enabled_for_data_dir(Some(data_dir));
    let mut facts = db.read_agent_facts(session_id, |session| {
        has_work_tasks && holds_work_tasks(session)
    })?;
    if let Some(project_id) = facts.session.project_id.as_mut() {
        Registry::aliases(db)?.public_id(project_id);
    }
    Ok(facts)
}

pub async fn load_session_agents(
    work_tasks: &WorkTasks,
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session_id: &str,
    host_hold: bool,
    max_age: Duration,
) -> Result<SessionAgents, DbError> {
    let (dir, id) = (data_dir.to_path_buf(), session_id.to_string());
    let facts = run_db(db, move |db| read_facts(db, &dir, &id)).await?;
    let own = TeamView::of(&facts.session.provider, &facts.team);
    let mut rows = mate_rows(session_id, &facts.session.provider, own.members, None);
    let mut observation = own.observation;
    let mut unobserved = Vec::new();
    if own.observation.is_hidden() {
        unobserved.push(HiddenPart::Children);
    }
    let work = facts.work.as_ref().zip(facts.session.project_id.as_deref());
    if let Some((work, project_id)) = work {
        let board = board_of(
            session_id,
            project_id,
            work,
            host_hold,
            facts.session.archived_at.is_some() || facts.session.status == "archived",
        );
        let snapshot = work_tasks.complete(db, data_dir, board, max_age).await;
        let mut tasks_seen = Observation::Observed;
        for task in &work.tasks {
            let session = TaskSession::of(task, &work.sessions);
            tasks_seen = tasks_seen.max(session.observation());
            rows.extend(task_rows(&snapshot, task, AttemptAge::Latest, &session));
        }
        let earlier: Vec<PmWorkTask> = work
            .earlier
            .iter()
            .map(|prior| prior.task.clone())
            .collect();
        let (runs, _) = work_tasks.runs(db, data_dir, &earlier, max_age).await;
        for prior in &work.earlier {
            let session = TaskSession::of(&prior.task, &work.sessions);
            tasks_seen = tasks_seen.max(session.observation());
            let past = snapshot.for_past_attempt(prior.task.clone(), runs.clone());
            let age = AttemptAge::Earlier {
                latest_task_id: &prior.latest_task_id,
            };
            rows.extend(task_rows(&past, &prior.task, age, &session));
        }
        if tasks_seen.is_hidden() {
            unobserved.push(HiddenPart::TaskChildren);
        }
        observation = observation.max(tasks_seen);
    }
    Ok(SessionAgents::new(
        session_id.to_string(),
        facts.session.project_id.clone(),
        observation,
        unobserved,
        facts.work.is_some(),
        rows,
    ))
}

#[derive(Default)]
pub(super) struct AgentNotices {
    wake: Notify,
    asked: Mutex<HashSet<String>>,
    published: Mutex<HashMap<String, String>>,
}

impl AgentNotices {
    pub(super) fn ask(&self, session_id: &str) {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id.to_string());
        self.wake.notify_one();
    }

    fn take_asked(&self) -> HashSet<String> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn has_asked(&self) -> bool {
        !self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    fn retry_later(&self, session_id: String) {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id);
    }

    fn forget_quiet(&self, current: &HashSet<String>) {
        let mut published = self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if published.len() > MAX_REMEMBERED_REVISIONS {
            published.retain(|session_id, _| current.contains(session_id));
        }
    }

    fn forget(&self, session_id: &str) {
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session_id);
    }

    fn is_new(&self, agents: &SessionAgents) -> bool {
        let previous = self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(agents.session_id.clone(), agents.revision.clone());
        previous.as_ref() != Some(&agents.revision)
    }
}

impl WorkSupervisor {
    pub(super) async fn notice_agents(self) {
        let mut changes = self.realtime.db_notify_tx.subscribe();
        let mut shutdown = self.shutdown.clone();
        loop {
            if self.is_stopping() {
                return;
            }
            self.publish_changed_agents().await;
            let must_retry = self.work_tasks.agent_notices.has_asked();
            tokio::select! {
                () = self.work_tasks.agent_notices.wake.notified() => {}
                () = tokio::time::sleep(RETRY_DELAY), if must_retry => {}
                changed = changes.recv() => {
                    if matches!(changed, Err(RecvError::Closed)) {
                        return;
                    }
                    tokio::select! {
                        () = tokio::time::sleep(SETTLE_DELAY) => {}
                        _ = shutdown.changed() => {}
                    }
                    changes = changes.resubscribe();
                }
                stopped = shutdown.changed() => {
                    if stopped.is_err() {
                        return;
                    }
                }
            }
        }
    }

    async fn publish_changed_agents(&self) {
        let host_hold = self.state.current_host_mode() != HostMode::Normal;
        let ended_since = (chrono::Utc::now() - ENDED_TURN_WINDOW)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let live = run_db(&self.db, move |db| db.list_live_team_sessions(&ended_since))
            .await
            .unwrap_or_default();
        let mut session_ids = self.work_tasks.agent_notices.take_asked();
        for session in live {
            session_ids.insert(session.session_id);
            session_ids.extend(session.work_parent_id);
        }
        self.work_tasks.agent_notices.forget_quiet(&session_ids);
        for session_id in session_ids {
            if self.is_stopping() {
                return;
            }
            let loaded = load_session_agents(
                &self.work_tasks,
                &self.db,
                &self.data_dir,
                &session_id,
                host_hold,
                BOARD_MAX_AGE,
            )
            .await;
            let notices = &self.work_tasks.agent_notices;
            match loaded {
                Ok(agents) if notices.is_new(&agents) => {
                    let at =
                        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    self.realtime.publish_frame(json!({
                        "type": "session_agents",
                        "action": "updated",
                        "projectId": agents.project_id,
                        "sessionId": agents.session_id,
                        "revision": agents.revision,
                        "at": at,
                    }));
                }
                Ok(_) => {}
                Err(DbError::NotFound { .. }) => notices.forget(&session_id),
                Err(_) => notices.retry_later(session_id),
            }
        }
    }
}
