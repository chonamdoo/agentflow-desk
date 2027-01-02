use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_desk_db::session_team::{
    AgentStatus, TeamCounts, TeamScope, Teammate, TeammateKind, TeammateState,
};
use af_desk_db::{DbError, DeskDb, PmWorkTask};
use af_protocol::host_mode::HostMode;
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

use super::pm_work::{BOARD_MAX_AGE, SETTLE_DELAY, WorkSupervisor, WorkTasks};
use super::pm_work_view::{WorkSnapshot, WorkStatus, one_line, revision_of};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::session_team::{TeamSight, observe_team};

pub const SESSION_AGENTS_SCHEMA: &str = "desk-session-agents/1";

const ENDED_TURN_WINDOW: chrono::Duration = chrono::Duration::minutes(2);
const SUPERSEDED: &str = "superseded";
const CURSOR_SEAL_CHARS: usize = 16;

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
    const fn of(sight: &TeamSight) -> Self {
        match sight {
            TeamSight::NotApplicable | TeamSight::Observed(_) => Self::Observed,
            TeamSight::Unsupported => Self::Unsupported,
            TeamSight::Unobservable => Self::Unobservable,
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

pub enum AccountView<'a> {
    Hidden,
    Owner(&'a HashMap<String, String>),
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

    pub fn session_ids(&self) -> HashSet<String> {
        self.rows
            .iter()
            .filter_map(|row| row.runs_in.clone())
            .collect()
    }

    fn seal(&self, scope: AgentScope, revision: &str, offset: usize) -> String {
        let bound = json!([self.session_id, scope.as_str(), revision, offset]).to_string();
        af_redact::sha256_hex(bound.as_bytes())[..CURSOR_SEAL_CHARS].to_string()
    }

    fn cursor(&self, scope: AgentScope, offset: usize) -> String {
        let seal = self.seal(scope, &self.revision, offset);
        format!("{}.{offset}.{seal}", self.revision)
    }

    fn offset_of(&self, scope: AgentScope, cursor: &str) -> Result<usize, CursorError> {
        let parts: Vec<&str> = cursor.split('.').collect();
        let [revision, offset, seal] = parts.as_slice() else {
            return Err(CursorError::Invalid);
        };
        let offset = offset.parse().map_err(|_| CursorError::Invalid)?;
        if self.seal(scope, revision, offset) != *seal {
            return Err(CursorError::Invalid);
        }
        if *revision != self.revision {
            return Err(CursorError::Stale);
        }
        Ok(offset)
    }

    pub fn page_json(
        &self,
        scope: AgentScope,
        cursor: Option<&str>,
        limit: usize,
        accounts: &AccountView<'_>,
    ) -> Result<Value, CursorError> {
        let offset = cursor.map_or(Ok(0), |raw| self.offset_of(scope, raw))?;
        let in_scope: Vec<&AgentRow> = self
            .rows
            .iter()
            .filter(|row| AgentScope::of(row.status) == scope)
            .collect();
        let items: Vec<Value> = in_scope
            .iter()
            .skip(offset)
            .take(limit)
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
        let end = offset + items.len();
        let next = (end < in_scope.len()).then(|| self.cursor(scope, end));
        let counts = match self.observation {
            Observation::Observed => counts_json(self.rows.iter()),
            Observation::Unsupported | Observation::Unobservable => Value::Null,
        };
        let is_task = |row: &&AgentRow| row.kind == AgentKind::Task;
        Ok(json!({
            "schema": SESSION_AGENTS_SCHEMA,
            "sessionId": self.session_id,
            "projectId": self.project_id,
            "scope": scope.as_str(),
            "revision": self.revision,
            "observation": self.observation.as_str(),
            "unobserved": self.unobserved.iter().map(|part| part.as_str()).collect::<Vec<_>>(),
            "counts": counts,
            "taskCounts": self.has_tasks.then(|| counts_json(self.rows.iter().filter(is_task))),
            "items": items,
            "nextCursor": next,
        }))
    }

    fn updated_frame(&self) -> Value {
        json!({
            "type": "session_agents",
            "action": "updated",
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "revision": self.revision,
            "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        })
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
    sight: &TeamSight,
    holder: Option<&str>,
) -> Vec<AgentRow> {
    let members = sight
        .reading()
        .map(|reading| reading.team.members.as_slice())
        .unwrap_or_default();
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
enum AttemptAge {
    Latest,
    Earlier,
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
    sight: &'a TeamSight,
}

fn task_rows(
    snapshot: &WorkSnapshot,
    task: &PmWorkTask,
    age: AttemptAge,
    session: Option<&SeenSession<'_>>,
) -> Vec<AgentRow> {
    let standing = snapshot.standing(task);
    let Some(shown) = task_status(snapshot, task, standing.status, standing.reason.as_deref())
    else {
        return Vec::new();
    };
    let (status, reason) = match age {
        AttemptAge::Earlier if shown.is_active() => {
            let is_settled = task.runs_in_session() && !task.has_active_turn();
            let status = if is_settled {
                AgentStatus::Cancelled
            } else {
                AgentStatus::Unconfirmed
            };
            (status, Some(SUPERSEDED.to_string()))
        }
        AttemptAge::Earlier | AttemptAge::Latest => (shown, standing.reason.clone()),
    };
    let (started_at, ended_at) = snapshot.times(task, &standing);
    let detail = match status {
        AgentStatus::Waiting | AgentStatus::Blocked | AgentStatus::Failed => {
            snapshot.activity(task, &standing)
        }
        AgentStatus::Running
        | AgentStatus::Done
        | AgentStatus::Cancelled
        | AgentStatus::Unconfirmed => None,
    };
    let target = match (session, snapshot.run_id(task)) {
        (Some(session), _) => AgentTarget::Session {
            session_id: session.id.to_string(),
        },
        (None, Some(run_id)) => AgentTarget::Run {
            run_id: run_id.to_string(),
        },
        (None, None) => AgentTarget::Task {
            session_id: task.parent_session_id.clone(),
            task_id: task.slice.slice_id.clone(),
        },
    };
    let key = task_key(task);
    let mates = session
        .map(|session| mate_rows(session.id, session.provider, session.sight, Some(&key)))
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
        is_hiding_children: session.is_some_and(|session| session.sight.is_hidden()),
        runs_in: session.map(|session| session.id.to_string()),
        target,
    };
    std::iter::once(row).chain(mates).collect()
}

struct EarlierAttempt {
    task: PmWorkTask,
    session: Option<(String, String, TeamSight)>,
}

struct OwnTeam {
    project_id: Option<String>,
    provider: String,
    sight: TeamSight,
    earlier: Vec<EarlierAttempt>,
}

fn read_own_team(db: &DeskDb, session_id: &str, task_ids: &[String]) -> Result<OwnTeam, DbError> {
    let session = db.get_session(session_id)?;
    let mut project_id = session.project_id;
    if let Some(project_id) = project_id.as_mut() {
        Registry::aliases(db)?.public_id(project_id);
    }
    let mut earlier = Vec::new();
    for task_id in task_ids {
        for (task, is_visible) in db.list_prior_pm_work_attempts(task_id)? {
            let provider = db.pm_work_session_provider(&task.slice.slice_id)?;
            let session = match (task.session_id.clone().filter(|_| is_visible), provider) {
                (Some(id), Some(provider)) => {
                    let sight = observe_team(db, &id, &provider, TeamScope::AllTurns)?;
                    Some((id, provider, sight))
                }
                _ => None,
            };
            earlier.push(EarlierAttempt { task, session });
        }
    }
    Ok(OwnTeam {
        project_id,
        sight: observe_team(db, session_id, &session.provider, TeamScope::AllTurns)?,
        provider: session.provider,
        earlier,
    })
}

pub async fn load_session_agents(
    work_tasks: &WorkTasks,
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session_id: &str,
    host_hold: bool,
    max_age: Duration,
) -> Result<SessionAgents, DbError> {
    let snapshot = work_tasks
        .load(db, data_dir, session_id, host_hold, max_age)
        .await?;
    let task_ids: Vec<String> = snapshot
        .iter()
        .flat_map(|snapshot| &snapshot.tasks)
        .map(|task| task.slice.slice_id.clone())
        .collect();
    let id = session_id.to_string();
    let own = run_db(db, move |db| read_own_team(db, &id, &task_ids)).await?;
    let mut rows = mate_rows(session_id, &own.provider, &own.sight, None);
    let mut observation = Observation::of(&own.sight);
    let mut unobserved = Vec::new();
    if own.sight.is_hidden() {
        unobserved.push(HiddenPart::Children);
    }
    if let Some(snapshot) = &snapshot {
        let mut task_sights = Vec::new();
        for task in &snapshot.tasks {
            let session = task.session_id.as_deref().and_then(|id| {
                Some(SeenSession {
                    id,
                    provider: snapshot.session_providers.get(&task.slice.slice_id)?,
                    sight: snapshot.teams.by_session.get(id)?,
                })
            });
            task_sights.extend(session.as_ref().map(|session| session.sight));
            rows.extend(task_rows(
                snapshot,
                task,
                AttemptAge::Latest,
                session.as_ref(),
            ));
        }
        let earlier: Vec<PmWorkTask> = own
            .earlier
            .iter()
            .map(|attempt| attempt.task.clone())
            .collect();
        let runs = work_tasks.runs(db, data_dir, &earlier, max_age).await;
        for attempt in &own.earlier {
            let past = snapshot.for_past_attempt(attempt.task.clone(), runs.clone());
            let session = attempt
                .session
                .as_ref()
                .map(|(id, provider, sight)| SeenSession {
                    id,
                    provider,
                    sight,
                });
            task_sights.extend(session.as_ref().map(|session| session.sight));
            rows.extend(task_rows(
                &past,
                &attempt.task,
                AttemptAge::Earlier,
                session.as_ref(),
            ));
        }
        if task_sights.iter().any(|sight| sight.is_hidden()) {
            unobserved.push(HiddenPart::TaskChildren);
        }
        observation = task_sights
            .into_iter()
            .map(Observation::of)
            .fold(observation, Ord::max);
    }
    Ok(SessionAgents::new(
        session_id.to_string(),
        own.project_id,
        observation,
        unobserved,
        snapshot.is_some(),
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
            tokio::select! {
                () = self.work_tasks.agent_notices.wake.notified() => {}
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
            if let Ok(agents) = loaded
                && self.work_tasks.agent_notices.is_new(&agents)
            {
                self.realtime.publish_frame(agents.updated_frame());
            }
        }
    }
}
