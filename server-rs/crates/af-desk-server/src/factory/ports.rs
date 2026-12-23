use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use af_factory_core::{
    AbortCause, BoardRunObs, CiSnapshot, InboxKind, InboxPriority, IssueRef, LocalDay, PrRef,
    RunDesired, Timestamp, WaitingKind, WorkflowRun,
};
#[cfg(test)]
use af_factory_core::{BoardRunCheck, PrObs};
use chrono::{Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::factory::deployment_port::DeploymentPort;
use crate::factory::revert_port::RevertPort;

pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PortError {
    #[error("github CLI binary not found")]
    GhNotFound,
    #[error("github CLI is not authenticated: {1}")]
    GhUnauthenticated(Option<i32>, String),
    #[error("af executable unavailable ({code}): {message}")]
    AfUnavailable { code: String, message: String },
    #[error("command timed out: {0}")]
    TimedOut(String),
    #[error("command failed ({code:?}): {message}")]
    CommandFailed { code: Option<i32>, message: String },
    #[error("invalid response: {0}")]
    ParseError(String),
    #[error("resource not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("port io error: {0}")]
    Io(String),
    #[error("command could not start: {0}")]
    SpawnFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Result<Self, PortError> {
        let candidate = Self {
            owner: owner.into().trim().to_string(),
            name: name.into().trim().to_string(),
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub fn parse(slug: &str) -> Result<Self, PortError> {
        let trimmed = slug.trim();
        let Some((owner, name)) = trimmed.split_once('/') else {
            return Err(PortError::InvalidInput(format!(
                "repo slug must be 'owner/name': {trimmed}"
            )));
        };
        if name.contains('/') {
            return Err(PortError::InvalidInput(format!(
                "repo slug must have a single '/': {trimmed}"
            )));
        }
        Self::new(owner, name)
    }

    pub fn validate(&self) -> Result<(), PortError> {
        validate_repo_segment(&self.owner, "owner")?;
        validate_repo_segment(&self.name, "name")?;
        Ok(())
    }

    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

impl fmt::Display for RepoRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

fn validate_repo_segment(value: &str, field: &str) -> Result<(), PortError> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.starts_with('-')
        || value.contains("..")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(PortError::InvalidInput(format!(
            "invalid repo {field}: '{value}'"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRef {
    pub project_id: String,
    pub repo_path: PathBuf,
}

impl ProjectRef {
    pub fn new(project_id: impl Into<String>, repo_path: impl Into<PathBuf>) -> Self {
        Self {
            project_id: project_id.into(),
            repo_path: repo_path.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RunId(pub String);

impl RunId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueState {
    Open,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueSnapshot {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub author: String,
    #[serde(default)]
    pub labels: Vec<String>,
    pub state: IssueState,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub url: String,
}

impl IssueSnapshot {
    pub fn to_issue_ref(&self, repo: &RepoRef) -> IssueRef {
        IssueRef {
            repo: repo.slug(),
            number: self.number,
            title: self.title.clone(),
            author: self.author.clone(),
            labels: self.labels.clone(),
            created_at: self.created_at,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrMergeable {
    Mergeable,
    Conflicting,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<(String, String)>,
    pub number: u64,
    pub url: String,
    pub state: PrState,
    pub head_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_sha: Option<String>,
    pub mergeable: PrMergeable,
    pub checks: CiSnapshot,
}

impl PrSnapshot {
    #[cfg(test)]
    pub(crate) fn to_pr_obs(&self) -> PrObs {
        PrObs {
            head_sha: self.head_sha.clone(),
            closed: matches!(self.state, PrState::Closed),
            merged: matches!(self.state, PrState::Merged),
            ci: self.checks.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DoneSha {
    Known {
        sha: String,
    },
    #[default]
    Unknown,
}

impl DoneSha {
    pub fn known(sha: impl Into<String>) -> Self {
        Self::Known { sha: sha.into() }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Known { sha } => Some(sha.as_str()),
            Self::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardRunDesired {
    Live,
    Paused,
    Held,
    Aborted,
    Done,
    Unknown,
}

impl BoardRunDesired {
    pub fn as_known(self) -> Option<RunDesired> {
        match self {
            Self::Live => Some(RunDesired::Live),
            Self::Paused => Some(RunDesired::Paused),
            Self::Held => Some(RunDesired::Held),
            Self::Aborted => Some(RunDesired::Aborted),
            Self::Done => Some(RunDesired::Done),
            Self::Unknown => None,
        }
    }

    pub fn is_done(self) -> bool {
        matches!(self, Self::Done)
    }

    pub fn is_unknown(self) -> bool {
        matches!(self, Self::Unknown)
    }

    pub fn is_live_free(self) -> bool {
        matches!(self, Self::Aborted | Self::Done)
    }
}

impl From<RunDesired> for BoardRunDesired {
    fn from(value: RunDesired) -> Self {
        match value {
            RunDesired::Live => Self::Live,
            RunDesired::Paused => Self::Paused,
            RunDesired::Held => Self::Held,
            RunDesired::Aborted => Self::Aborted,
            RunDesired::Done => Self::Done,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BoardRunObservation {
    NotFound,
    Known(BoardRunObs),
    Unknown {
        run: RunId,
        waiting: WaitingKind,
        card_state: String,
    },
}

impl BoardRunObservation {
    pub fn known(&self) -> Option<&BoardRunObs> {
        match self {
            Self::Known(obs) => Some(obs),
            Self::NotFound | Self::Unknown { .. } => None,
        }
    }

    pub fn is_done(&self) -> bool {
        matches!(self, Self::Known(obs) if obs.desired == RunDesired::Done)
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown { .. })
    }

    pub fn is_live_free(&self) -> bool {
        match self {
            Self::NotFound => true,
            Self::Known(obs) => !obs.is_live(),
            Self::Unknown { .. } => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn to_board_run_check(&self) -> BoardRunCheck {
        match self {
            Self::NotFound => BoardRunCheck::observed(None),
            Self::Known(obs) => BoardRunCheck::observed(Some(obs.clone())),
            Self::Unknown { .. } => BoardRunCheck::Unchecked,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardRunEntry {
    pub run: RunId,
    pub origin: Option<String>,
    pub request_id: Option<String>,
    pub desired: BoardRunDesired,
    pub waiting: WaitingKind,
    pub card_state: String,
    pub done_sha: DoneSha,
    #[serde(default)]
    pub provider: Option<String>,
}

impl BoardRunEntry {
    pub fn is_unfinished(&self) -> bool {
        !self.desired.is_live_free()
    }

    pub fn is_done(&self) -> bool {
        self.desired.is_done()
    }

    pub fn is_unknown(&self) -> bool {
        self.desired.is_unknown()
    }

    pub fn is_live_free(&self) -> bool {
        self.desired.is_live_free()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardRequestEntry {
    pub request_id: String,
    pub origin: Option<String>,
    pub run: Option<RunId>,
    pub state: String,
    pub refused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardPrEntry {
    pub run: RunId,
    pub sha: String,
    pub url: String,
    pub number: u64,
    pub merged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardCapacity {
    pub max_live_runs: u64,
    pub counted: u64,
}

impl BoardCapacity {
    pub fn is_full(self) -> bool {
        self.max_live_runs > 0 && self.counted >= self.max_live_runs
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSnapshot {
    pub runs: Vec<BoardRunEntry>,
    pub requests: Vec<BoardRequestEntry>,
    pub prs: Vec<BoardPrEntry>,
    pub on_hold: bool,
    #[serde(default)]
    pub capacity: Option<BoardCapacity>,
}

impl BoardSnapshot {
    pub fn find_run(
        &self,
        run: Option<&RunId>,
        origin: Option<&str>,
        request_id: Option<&str>,
    ) -> Option<&BoardRunEntry> {
        if let Some(target_run) = run {
            return self.runs.iter().find(|entry| &entry.run == target_run);
        }
        if let Some(target_req) = request_id {
            return self
                .runs
                .iter()
                .find(|entry| entry.request_id.as_deref() == Some(target_req));
        }
        if let Some(target_origin) = origin {
            return self
                .runs
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.origin.as_deref() == Some(target_origin))
                .max_by_key(|(idx, entry)| (entry.is_unfinished(), *idx))
                .map(|(_, entry)| entry);
        }
        None
    }

    pub fn pr_for_run(&self, run: &RunId) -> Option<&BoardPrEntry> {
        self.prs.iter().find(|pr| &pr.run == run)
    }

    pub fn observe_run(
        &self,
        run: Option<&RunId>,
        origin: Option<&str>,
        request_id: Option<&str>,
    ) -> BoardRunObservation {
        let Some(entry) = self.find_run(run, origin, request_id) else {
            return BoardRunObservation::NotFound;
        };
        self.observe_entry(entry)
    }

    pub fn observe_unfinished_by_origin(&self, origin: &str) -> BoardRunObservation {
        let entry = self
            .runs
            .iter()
            .enumerate()
            .filter(|(_, e)| e.origin.as_deref() == Some(origin) && e.is_unfinished())
            .max_by_key(|(idx, _)| *idx)
            .map(|(_, e)| e);
        match entry {
            Some(found) => self.observe_entry(found),
            None => BoardRunObservation::NotFound,
        }
    }

    pub fn observe_done_by_origin(&self, origin: &str) -> BoardRunObservation {
        let entry = self
            .runs
            .iter()
            .enumerate()
            .filter(|(_, e)| e.origin.as_deref() == Some(origin) && e.is_done())
            .max_by_key(|(idx, _)| *idx)
            .map(|(_, e)| e);
        match entry {
            Some(found) => self.observe_entry(found),
            None => BoardRunObservation::NotFound,
        }
    }

    pub fn find_request(&self, request_id: &str) -> Option<&BoardRequestEntry> {
        self.requests
            .iter()
            .find(|req| req.request_id == request_id)
    }

    pub fn has_other_queued_request(&self, origin: &str, own_request_id: &str) -> bool {
        self.requests.iter().any(|req| {
            req.origin.as_deref() == Some(origin)
                && req.state == "queued"
                && req.request_id != own_request_id
        })
    }

    pub fn has_any_queued_request(&self, origin: &str) -> bool {
        self.requests
            .iter()
            .any(|req| req.origin.as_deref() == Some(origin) && req.state == "queued")
    }

    fn observe_entry(&self, entry: &BoardRunEntry) -> BoardRunObservation {
        let Some(desired) = entry.desired.as_known() else {
            return BoardRunObservation::Unknown {
                run: entry.run.clone(),
                waiting: entry.waiting,
                card_state: entry.card_state.clone(),
            };
        };
        let pr = self.pr_for_run(&entry.run);
        BoardRunObservation::Known(BoardRunObs {
            run: entry.run.0.clone(),
            desired,
            waiting: entry.waiting,
            done_sha: entry
                .done_sha
                .as_str()
                .map(ToString::to_string)
                .or_else(|| pr.map(|p| p.sha.clone())),
            pr_url: pr.map(|p| p.url.clone()),
            pr_merged: pr.is_some_and(|p| p.merged),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CostAmount {
    Known { usd: f64 },
    Unknown { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostSnapshot {
    pub since: Timestamp,
    pub total: CostAmount,
    #[serde(default)]
    pub total_known_floor_usd: Option<f64>,
    #[serde(default)]
    pub by_run_usd: BTreeMap<String, f64>,
    #[serde(default)]
    pub by_run_known_floor_usd: BTreeMap<String, f64>,
}

impl CostSnapshot {
    pub fn zero(since: Timestamp) -> Self {
        Self {
            since,
            total: CostAmount::Known { usd: 0.0 },
            total_known_floor_usd: None,
            by_run_usd: BTreeMap::new(),
            by_run_known_floor_usd: BTreeMap::new(),
        }
    }

    pub fn known(since: Timestamp, usd: f64, by_run_usd: BTreeMap<String, f64>) -> Self {
        Self {
            since,
            total: CostAmount::Known { usd },
            total_known_floor_usd: None,
            by_run_usd,
            by_run_known_floor_usd: BTreeMap::new(),
        }
    }

    pub fn unknown(since: Timestamp, reason: impl Into<String>) -> Self {
        Self {
            since,
            total: CostAmount::Unknown {
                reason: reason.into(),
            },
            total_known_floor_usd: None,
            by_run_usd: BTreeMap::new(),
            by_run_known_floor_usd: BTreeMap::new(),
        }
    }

    pub fn known_total_usd(&self) -> Option<f64> {
        match self.total {
            CostAmount::Known { usd } => Some(usd),
            CostAmount::Unknown { .. } => None,
        }
    }

    pub fn run_known_spend_usd(&self, run_id: &str) -> Option<f64> {
        self.by_run_usd
            .get(run_id)
            .copied()
            .or_else(|| self.by_run_known_floor_usd.get(run_id).copied())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRequest {
    pub request_id: String,
    pub origin: String,
    pub title: String,
    pub issue_body: Option<String>,
    pub provider: String,
    pub composition: Option<String>,
    #[serde(default)]
    pub protected_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum StartOutcome {
    Accepted { run: RunId },
    Transient { code: String },
    Refused { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PublishOutcome {
    Opened { pr: PrRef },
    AlreadyOpened { pr: PrRef },
}

impl PublishOutcome {
    pub fn pr(&self) -> &PrRef {
        match self {
            Self::Opened { pr } | Self::AlreadyOpened { pr } => pr,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbortOutcome {
    Converged,
    AcceptedPending,
    AlreadyDone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxPrRef {
    pub number: u64,
    pub url: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxNotice {
    pub project_id: String,
    pub item_id: String,
    pub kind: InboxKind,
    pub priority: InboxPriority,
    pub title: String,
    pub detail: Option<String>,
    #[serde(default)]
    pub pr: Option<InboxPrRef>,
}

pub trait GithubPort: Send + Sync {
    fn viewer_login(&self) -> PortFuture<'_, Result<String, PortError>>;

    fn list_issues<'a>(
        &'a self,
        repo: &'a RepoRef,
        since: Timestamp,
    ) -> PortFuture<'a, Result<Vec<IssueSnapshot>, PortError>>;

    fn issue<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<IssueSnapshot, PortError>>;

    fn pr_status<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<PrSnapshot, PortError>>;

    fn commit_runs<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
        limit: usize,
    ) -> PortFuture<'a, Result<Vec<WorkflowRun>, PortError>>;

    fn deployments(&self) -> &dyn DeploymentPort;

    fn reverts(&self) -> &dyn RevertPort;
}

pub trait AfPort: Send + Sync {
    fn board<'a>(
        &'a self,
        project: &'a ProjectRef,
    ) -> PortFuture<'a, Result<BoardSnapshot, PortError>>;

    fn run_done_sha<'a>(
        &'a self,
        project: &'a ProjectRef,
        run: &'a RunId,
    ) -> PortFuture<'a, Result<DoneSha, PortError>>;

    fn cost_since<'a>(
        &'a self,
        project: &'a ProjectRef,
        since: Timestamp,
    ) -> PortFuture<'a, Result<CostSnapshot, PortError>>;

    fn cost_run<'a>(
        &'a self,
        project: &'a ProjectRef,
        run: &'a RunId,
    ) -> PortFuture<'a, Result<CostSnapshot, PortError>>;

    fn start<'a>(
        &'a self,
        project: &'a ProjectRef,
        req: StartRequest,
    ) -> PortFuture<'a, Result<StartOutcome, PortError>>;

    fn publish<'a>(
        &'a self,
        project: &'a ProjectRef,
        run: &'a RunId,
    ) -> PortFuture<'a, Result<PublishOutcome, PortError>>;

    fn abort<'a>(
        &'a self,
        project: &'a ProjectRef,
        run: &'a RunId,
        cause: AbortCause,
    ) -> PortFuture<'a, Result<AbortOutcome, PortError>>;

    fn diff<'a>(
        &'a self,
        project: &'a ProjectRef,
        base: &'a str,
        head_sha: &'a str,
    ) -> PortFuture<'a, Result<String, PortError>>;
}

pub trait FactoryClock: Send + Sync {
    fn now(&self) -> Timestamp;
    fn local_day(&self) -> LocalDay;
    fn local_day_start(&self) -> Timestamp {
        let day = self.local_day();
        NaiveDate::parse_from_str(day.as_str(), "%Y-%m-%d")
            .ok()
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .map(|naive| naive.and_utc().timestamp())
            .unwrap_or_else(|| self.now())
    }
}

pub trait InboxPort: Send + Sync {
    fn raise<'a>(&'a self, notice: InboxNotice) -> PortFuture<'a, Result<(), PortError>>;

    fn resolve<'a>(
        &'a self,
        project_id: &'a str,
        item_id: &'a str,
    ) -> PortFuture<'a, Result<(), PortError>>;

    fn open_kind<'a>(
        &'a self,
        project_id: &'a str,
        item_id: &'a str,
    ) -> PortFuture<'a, Result<Option<InboxKind>, PortError>>;
}

pub(crate) fn local_date_start_timestamp<Tz: TimeZone>(
    tz: &Tz,
    date: NaiveDate,
    fallback: Timestamp,
) -> Timestamp {
    for hour in 0..24 {
        if let Some(naive) = date.and_hms_opt(hour, 0, 0)
            && let Some(dt) = tz.from_local_datetime(&naive).earliest()
        {
            return dt.timestamp();
        }
    }
    fallback
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl FactoryClock for SystemClock {
    fn now(&self) -> Timestamp {
        Utc::now().timestamp()
    }

    fn local_day(&self) -> LocalDay {
        LocalDay::new(Local::now().format("%Y-%m-%d").to_string())
    }

    fn local_day_start(&self) -> Timestamp {
        let local_now = Local::now();
        local_date_start_timestamp(&Local, local_now.date_naive(), local_now.timestamp())
    }
}

#[cfg(any(test, feature = "test-support"))]
mod fakes {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;

    use af_factory_core::{AbortCause, InboxKind, LocalDay, Timestamp, WorkflowRun};
    use chrono::{DateTime, FixedOffset, NaiveDate, Utc};

    use super::{
        AbortOutcome, AfPort, BoardSnapshot, CostSnapshot, DoneSha, FactoryClock, GithubPort,
        InboxNotice, InboxPort, IssueSnapshot, PortError, PortFuture, PrSnapshot, ProjectRef,
        PublishOutcome, RepoRef, RunId, StartOutcome, StartRequest, local_date_start_timestamp,
    };
    use crate::factory::deployment_port::{DeploymentPort, FakeDeployments};
    use crate::factory::revert_port::{FakeReverts, RevertPort};

    #[derive(Debug, Clone)]
    struct FakeClockState {
        now: Timestamp,
        utc_offset_seconds: i32,
        explicit_day: Option<LocalDay>,
    }

    pub struct FakeClock {
        state: Mutex<FakeClockState>,
    }

    impl FakeClock {
        pub fn new(now: Timestamp) -> Self {
            Self::with_utc_offset(now, 0)
        }

        pub fn with_utc_offset(now: Timestamp, utc_offset_seconds: i32) -> Self {
            Self {
                state: Mutex::new(FakeClockState {
                    now,
                    utc_offset_seconds,
                    explicit_day: None,
                }),
            }
        }

        pub fn advance(&self, seconds: i64) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.now = guard.now.saturating_add(seconds);
            guard.explicit_day = None;
        }

        pub fn set_now(&self, now: Timestamp) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.now = now;
            guard.explicit_day = None;
        }

        pub fn set_local_day(&self, day: impl Into<String>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.explicit_day = Some(LocalDay::new(day));
        }
    }

    impl FactoryClock for FakeClock {
        fn now(&self) -> Timestamp {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.now
        }

        fn local_day(&self) -> LocalDay {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(day) = &guard.explicit_day {
                return day.clone();
            }
            let offset = FixedOffset::east_opt(guard.utc_offset_seconds)
                .unwrap_or_else(|| FixedOffset::east_opt(0).expect("zero offset is valid"));
            let dt = DateTime::<Utc>::from_timestamp(guard.now, 0)
                .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
                .with_timezone(&offset);
            LocalDay::new(dt.format("%Y-%m-%d").to_string())
        }

        fn local_day_start(&self) -> Timestamp {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let offset = FixedOffset::east_opt(guard.utc_offset_seconds)
                .unwrap_or_else(|| FixedOffset::east_opt(0).expect("zero offset is valid"));
            let date = guard
                .explicit_day
                .as_ref()
                .and_then(|day| NaiveDate::parse_from_str(day.as_str(), "%Y-%m-%d").ok())
                .unwrap_or_else(|| {
                    DateTime::<Utc>::from_timestamp(guard.now, 0)
                        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
                        .with_timezone(&offset)
                        .date_naive()
                });
            local_date_start_timestamp(&offset, date, guard.now)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum GithubCall {
        ViewerLogin,
        ListIssues {
            repo: RepoRef,
            since: Timestamp,
        },
        Issue {
            repo: RepoRef,
            number: u64,
        },
        PrStatus {
            repo: RepoRef,
            number: u64,
        },
        CommitRuns {
            repo: RepoRef,
            sha: String,
            limit: usize,
        },
    }

    struct FakeGithubState {
        viewer_login: Result<String, PortError>,
        issues: BTreeMap<(String, u64), IssueSnapshot>,
        prs: BTreeMap<(String, u64), PrSnapshot>,
        commit_runs: BTreeMap<(String, String), Vec<WorkflowRun>>,
        list_issues_error: Option<PortError>,
        issue_error: Option<PortError>,
        pr_status_error: Option<PortError>,
        commit_runs_error: Option<PortError>,
        calls: Vec<GithubCall>,
    }

    pub struct FakeGithub {
        state: Mutex<FakeGithubState>,
        pub deployment_data: FakeDeployments,
        pub revert_data: FakeReverts,
    }

    impl FakeGithub {
        pub fn new(viewer_login: impl Into<String>) -> Self {
            Self {
                state: Mutex::new(FakeGithubState {
                    viewer_login: Ok(viewer_login.into()),
                    issues: BTreeMap::new(),
                    prs: BTreeMap::new(),
                    commit_runs: BTreeMap::new(),
                    list_issues_error: None,
                    issue_error: None,
                    pr_status_error: None,
                    commit_runs_error: None,
                    calls: Vec::new(),
                }),
                deployment_data: FakeDeployments::default(),
                revert_data: FakeReverts::default(),
            }
        }

        pub fn unauthenticated(reason: impl Into<String>) -> Self {
            let fake = Self::new("");
            fake.set_viewer_login(Err(PortError::GhUnauthenticated(None, reason.into())));
            fake
        }

        pub fn set_viewer_login(&self, result: Result<String, PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.viewer_login = result;
        }

        pub fn upsert_issue(&self, repo: &RepoRef, issue: IssueSnapshot) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.issues.insert((repo.slug(), issue.number), issue);
        }

        pub fn upsert_pr(&self, repo: &RepoRef, pr: PrSnapshot) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.prs.insert((repo.slug(), pr.number), pr);
        }

        pub fn set_commit_runs(
            &self,
            repo: &RepoRef,
            sha: impl Into<String>,
            runs: Vec<WorkflowRun>,
        ) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.commit_runs.insert((repo.slug(), sha.into()), runs);
        }

        pub fn set_list_issues_error(&self, err: Option<PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.list_issues_error = err;
        }

        pub fn set_issue_error(&self, err: Option<PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.issue_error = err;
        }

        pub fn set_pr_status_error(&self, err: Option<PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.pr_status_error = err;
        }

        pub fn set_commit_runs_error(&self, err: Option<PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.commit_runs_error = err;
        }

        pub fn calls(&self) -> Vec<GithubCall> {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.calls.clone()
        }

        pub fn clear_calls(&self) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.calls.clear();
        }
    }

    impl GithubPort for FakeGithub {
        fn viewer_login(&self) -> PortFuture<'_, Result<String, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(GithubCall::ViewerLogin);
                guard.viewer_login.clone()
            })
        }

        fn list_issues<'a>(
            &'a self,
            repo: &'a RepoRef,
            since: Timestamp,
        ) -> PortFuture<'a, Result<Vec<IssueSnapshot>, PortError>> {
            Box::pin(async move {
                repo.validate()?;
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(GithubCall::ListIssues {
                    repo: repo.clone(),
                    since,
                });
                if let Some(err) = &guard.list_issues_error {
                    return Err(err.clone());
                }
                let slug = repo.slug();
                let mut result: Vec<IssueSnapshot> = guard
                    .issues
                    .iter()
                    .filter(|((r, _), issue)| {
                        r == &slug && (issue.updated_at >= since || issue.created_at >= since)
                    })
                    .map(|(_, issue)| issue.clone())
                    .collect();
                result.sort_by_key(|issue| issue.number);
                Ok(result)
            })
        }

        fn issue<'a>(
            &'a self,
            repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<IssueSnapshot, PortError>> {
            Box::pin(async move {
                repo.validate()?;
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(GithubCall::Issue {
                    repo: repo.clone(),
                    number,
                });
                if let Some(err) = &guard.issue_error {
                    return Err(err.clone());
                }
                guard
                    .issues
                    .get(&(repo.slug(), number))
                    .cloned()
                    .ok_or_else(|| PortError::NotFound(format!("issue {}#{}", repo.slug(), number)))
            })
        }

        fn pr_status<'a>(
            &'a self,
            repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<PrSnapshot, PortError>> {
            Box::pin(async move {
                repo.validate()?;
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(GithubCall::PrStatus {
                    repo: repo.clone(),
                    number,
                });
                if let Some(err) = &guard.pr_status_error {
                    return Err(err.clone());
                }
                guard
                    .prs
                    .get(&(repo.slug(), number))
                    .cloned()
                    .ok_or_else(|| PortError::NotFound(format!("pr {}#{}", repo.slug(), number)))
            })
        }

        fn commit_runs<'a>(
            &'a self,
            repo: &'a RepoRef,
            sha: &'a str,
            limit: usize,
        ) -> PortFuture<'a, Result<Vec<WorkflowRun>, PortError>> {
            Box::pin(async move {
                repo.validate()?;
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(GithubCall::CommitRuns {
                    repo: repo.clone(),
                    sha: sha.to_string(),
                    limit,
                });
                if let Some(err) = &guard.commit_runs_error {
                    return Err(err.clone());
                }
                Ok(guard
                    .commit_runs
                    .get(&(repo.slug(), sha.to_string()))
                    .cloned()
                    .unwrap_or_default())
            })
        }

        fn deployments(&self) -> &dyn DeploymentPort {
            &self.deployment_data
        }

        fn reverts(&self) -> &dyn RevertPort {
            &self.revert_data
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum AfCallRecord {
        Board {
            project_id: String,
        },
        RunDoneSha {
            project_id: String,
            run: RunId,
        },
        CostSince {
            project_id: String,
            since: Timestamp,
        },
        CostRun {
            project_id: String,
            run: RunId,
        },
        Start {
            project_id: String,
            request: StartRequest,
        },
        Publish {
            project_id: String,
            run: RunId,
        },
        Abort {
            project_id: String,
            run: RunId,
            cause: AbortCause,
        },
        Diff {
            project_id: String,
            base: String,
            head_sha: String,
        },
    }

    struct FakeAfState {
        boards: BTreeMap<String, Result<BoardSnapshot, PortError>>,
        run_done_shas: BTreeMap<String, Result<DoneSha, PortError>>,
        costs: BTreeMap<String, Result<CostSnapshot, PortError>>,
        run_costs: BTreeMap<String, Result<CostSnapshot, PortError>>,
        start_queue: VecDeque<Result<StartOutcome, PortError>>,
        start_by_request_id: BTreeMap<String, RunId>,
        next_run_seq: u64,
        publish_outcomes: BTreeMap<String, Result<PublishOutcome, PortError>>,
        abort_outcomes: BTreeMap<String, Result<AbortOutcome, PortError>>,
        diffs: BTreeMap<(String, String, String), Result<String, PortError>>,
        calls: Vec<AfCallRecord>,
    }

    pub struct FakeAf {
        state: Mutex<FakeAfState>,
    }

    impl Default for FakeAf {
        fn default() -> Self {
            Self::new()
        }
    }

    impl FakeAf {
        pub fn new() -> Self {
            Self {
                state: Mutex::new(FakeAfState {
                    boards: BTreeMap::new(),
                    run_done_shas: BTreeMap::new(),
                    costs: BTreeMap::new(),
                    run_costs: BTreeMap::new(),
                    start_queue: VecDeque::new(),
                    start_by_request_id: BTreeMap::new(),
                    next_run_seq: 0,
                    publish_outcomes: BTreeMap::new(),
                    abort_outcomes: BTreeMap::new(),
                    diffs: BTreeMap::new(),
                    calls: Vec::new(),
                }),
            }
        }

        pub fn set_board(
            &self,
            project_id: impl Into<String>,
            board: Result<BoardSnapshot, PortError>,
        ) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.boards.insert(project_id.into(), board);
        }

        pub fn set_run_done_sha(&self, run: &RunId, done_sha: Result<DoneSha, PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.run_done_shas.insert(run.0.clone(), done_sha);
        }

        pub fn set_cost(
            &self,
            project_id: impl Into<String>,
            cost: Result<CostSnapshot, PortError>,
        ) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.costs.insert(project_id.into(), cost);
        }

        pub fn set_run_cost(&self, run: &RunId, cost: Result<CostSnapshot, PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.run_costs.insert(run.0.clone(), cost);
        }

        pub fn enqueue_start(&self, outcome: Result<StartOutcome, PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.start_queue.push_back(outcome);
        }

        pub fn set_publish(&self, run: &RunId, outcome: Result<PublishOutcome, PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.publish_outcomes.insert(run.0.clone(), outcome);
        }

        pub fn set_abort(&self, run: &RunId, outcome: Result<AbortOutcome, PortError>) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.abort_outcomes.insert(run.0.clone(), outcome);
        }

        pub fn set_diff(
            &self,
            project_id: impl Into<String>,
            base: impl Into<String>,
            head_sha: impl Into<String>,
            diff: Result<String, PortError>,
        ) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .diffs
                .insert((project_id.into(), base.into(), head_sha.into()), diff);
        }

        pub fn calls(&self) -> Vec<AfCallRecord> {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.calls.clone()
        }

        pub fn clear_calls(&self) {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.calls.clear();
        }
    }

    impl AfPort for FakeAf {
        fn board<'a>(
            &'a self,
            project: &'a ProjectRef,
        ) -> PortFuture<'a, Result<BoardSnapshot, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::Board {
                    project_id: project.project_id.clone(),
                });
                guard
                    .boards
                    .get(&project.project_id)
                    .cloned()
                    .unwrap_or_else(|| Ok(BoardSnapshot::default()))
            })
        }

        fn run_done_sha<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<DoneSha, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::RunDoneSha {
                    project_id: project.project_id.clone(),
                    run: run.clone(),
                });
                guard
                    .run_done_shas
                    .get(&run.0)
                    .cloned()
                    .unwrap_or(Ok(DoneSha::Unknown))
            })
        }

        fn cost_since<'a>(
            &'a self,
            project: &'a ProjectRef,
            since: Timestamp,
        ) -> PortFuture<'a, Result<CostSnapshot, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::CostSince {
                    project_id: project.project_id.clone(),
                    since,
                });
                guard
                    .costs
                    .get(&project.project_id)
                    .cloned()
                    .unwrap_or_else(|| Ok(CostSnapshot::zero(since)))
            })
        }

        fn cost_run<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<CostSnapshot, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::CostRun {
                    project_id: project.project_id.clone(),
                    run: run.clone(),
                });
                guard
                    .run_costs
                    .get(&run.0)
                    .cloned()
                    .unwrap_or_else(|| Ok(CostSnapshot::zero(0)))
            })
        }

        fn start<'a>(
            &'a self,
            project: &'a ProjectRef,
            req: StartRequest,
        ) -> PortFuture<'a, Result<StartOutcome, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let request_id = req.request_id.clone();
                guard.calls.push(AfCallRecord::Start {
                    project_id: project.project_id.clone(),
                    request: req,
                });
                if let Some(scripted) = guard.start_queue.pop_front() {
                    if let Ok(StartOutcome::Accepted { ref run }) = scripted {
                        guard.start_by_request_id.insert(request_id, run.clone());
                    }
                    return scripted;
                }
                if let Some(existing) = guard.start_by_request_id.get(&request_id).cloned() {
                    return Ok(StartOutcome::Accepted { run: existing });
                }
                guard.next_run_seq = guard.next_run_seq.saturating_add(1);
                let run = RunId::new(format!("fake-run-{}", guard.next_run_seq));
                guard.start_by_request_id.insert(request_id, run.clone());
                Ok(StartOutcome::Accepted { run })
            })
        }

        fn publish<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<PublishOutcome, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::Publish {
                    project_id: project.project_id.clone(),
                    run: run.clone(),
                });
                guard
                    .publish_outcomes
                    .get(&run.0)
                    .cloned()
                    .unwrap_or_else(|| {
                        Err(PortError::NotFound(format!("publish for run {}", run.0)))
                    })
            })
        }

        fn abort<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
            cause: AbortCause,
        ) -> PortFuture<'a, Result<AbortOutcome, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::Abort {
                    project_id: project.project_id.clone(),
                    run: run.clone(),
                    cause,
                });
                guard
                    .abort_outcomes
                    .get(&run.0)
                    .cloned()
                    .unwrap_or(Ok(AbortOutcome::Converged))
            })
        }

        fn diff<'a>(
            &'a self,
            project: &'a ProjectRef,
            base: &'a str,
            head_sha: &'a str,
        ) -> PortFuture<'a, Result<String, PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(AfCallRecord::Diff {
                    project_id: project.project_id.clone(),
                    base: base.to_string(),
                    head_sha: head_sha.to_string(),
                });
                guard
                    .diffs
                    .get(&(
                        project.project_id.clone(),
                        base.to_string(),
                        head_sha.to_string(),
                    ))
                    .cloned()
                    .unwrap_or_else(|| {
                        Err(PortError::NotFound(format!(
                            "diff {} {}...{}",
                            project.project_id, base, head_sha
                        )))
                    })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum InboxCall {
        Raise(InboxNotice),
        Resolve { project_id: String, item_id: String },
    }

    struct FakeInboxState {
        open: BTreeMap<(String, String), InboxNotice>,
        calls: Vec<InboxCall>,
    }

    pub struct FakeInbox {
        state: Mutex<FakeInboxState>,
    }

    impl Default for FakeInbox {
        fn default() -> Self {
            Self::new()
        }
    }

    impl FakeInbox {
        pub fn new() -> Self {
            Self {
                state: Mutex::new(FakeInboxState {
                    open: BTreeMap::new(),
                    calls: Vec::new(),
                }),
            }
        }

        pub fn calls(&self) -> Vec<InboxCall> {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.calls.clone()
        }

        pub fn open_notices(&self) -> Vec<InboxNotice> {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.open.values().cloned().collect()
        }
    }

    impl InboxPort for FakeInbox {
        fn raise<'a>(&'a self, notice: InboxNotice) -> PortFuture<'a, Result<(), PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let key = (notice.project_id.clone(), notice.item_id.clone());
                guard.calls.push(InboxCall::Raise(notice.clone()));
                guard.open.insert(key, notice);
                Ok(())
            })
        }

        fn resolve<'a>(
            &'a self,
            project_id: &'a str,
            item_id: &'a str,
        ) -> PortFuture<'a, Result<(), PortError>> {
            Box::pin(async move {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.calls.push(InboxCall::Resolve {
                    project_id: project_id.to_string(),
                    item_id: item_id.to_string(),
                });
                guard
                    .open
                    .remove(&(project_id.to_string(), item_id.to_string()));
                Ok(())
            })
        }

        fn open_kind<'a>(
            &'a self,
            project_id: &'a str,
            item_id: &'a str,
        ) -> PortFuture<'a, Result<Option<InboxKind>, PortError>> {
            Box::pin(async move {
                let guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                Ok(guard
                    .open
                    .get(&(project_id.to_string(), item_id.to_string()))
                    .map(|notice| notice.kind.clone()))
            })
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use fakes::{AfCallRecord, FakeAf, FakeClock, FakeGithub, FakeInbox, GithubCall, InboxCall};

#[cfg(test)]
#[path = "ports_tests.rs"]
mod tests;
