use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

use crate::inbox::InboxItem;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFeatures {
    #[serde(default)]
    pub automations: Option<bool>,
}

/// Top-level `GET /api/snapshot` payload mirroring `@codeden/contracts` `Snapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub seq: u64,
    #[serde(default)]
    pub server_version: String,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub settings: Value,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub archived_session_counts: HashMap<String, u64>,
    #[serde(default)]
    pub inbox: Vec<InboxItem>,
    #[serde(default)]
    pub af_inbox_version: Option<Value>,
    #[serde(default)]
    pub automations: Vec<Value>,
    #[serde(default)]
    pub scheduled: Vec<Value>,
    #[serde(default)]
    pub role_sessions: Option<Value>,
    pub runner: RunnerConnectionStatus,
    #[serde(default)]
    pub runners: Vec<RunnerRecord>,
    #[serde(default)]
    pub af: Option<AfState>,
    #[serde(default)]
    pub host_mode: Option<HostMode>,
    #[serde(default)]
    pub features: Option<SnapshotFeatures>,
}

/// Operating mode of a headless cloud Desk host (`§7.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostMode {
    Normal,
    BootHold,
    Quarantine,
    Adopting,
}

/// Response from `GET /api/host/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusResponse {
    pub mode: HostMode,
    #[serde(default)]
    pub headless_host: bool,
    #[serde(default)]
    pub can_resume: bool,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Response from `POST /api/host/resume`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostResumeResponse {
    pub ok: bool,
    pub mode: HostMode,
    #[serde(default)]
    pub restarting: bool,
}

/// Authenticated session scope mirroring `MobileScope` in `@codeden/contracts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionScope {
    #[serde(rename = "mobile:standard")]
    MobileStandard,
    #[serde(rename = "mobile:readonly")]
    MobileReadonly,
    #[serde(rename = "qa:node")]
    QaNode,
    #[serde(rename = "desktop:attach")]
    DesktopAttach,
    #[serde(other)]
    Unknown,
}

/// HTTP listener ingress kind mirroring `network/ingress.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngressKind {
    #[serde(rename = "local")]
    Local,
    #[serde(rename = "tailscale-remote")]
    TailscaleRemote,
    #[serde(rename = "ssh-attach")]
    SshAttach,
}

/// GitHub coordinates attached to a `github` project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRepo {
    pub owner: String,
    pub repo: String,
    pub remote_url: String,
    pub default_branch: String,
}

/// Project entry in `Snapshot.projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub slug: String,
    pub path: String,
    #[serde(default = "default_true")]
    pub is_git_repo: bool,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub default_provider: Option<String>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub autonomy: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub autonomy_mode: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub sort_order: u64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub github: Option<GitHubRepo>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub archived_at: Option<String>,
}

/// Session lifecycle status from `@codeden/contracts` `SessionStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Created,
    Queued,
    Starting,
    Running,
    Waiting,
    Idle,
    Interrupted,
    Completed,
    Failed,
    Stopped,
    #[serde(other)]
    Unknown,
}

/// Agent session entry in `Snapshot.sessions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub session_mode: Option<String>,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub autonomy: Option<String>,
    pub status: SessionStatus,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub runner_id: Option<String>,
    #[serde(default)]
    pub root_thread_id: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default, rename = "af_run")]
    pub af_run: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
}

/// Home runner connection state as reported by the Desk server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerState {
    Disabled,
    Starting,
    Connected,
    Disconnected,
    Incompatible,
    #[serde(other)]
    Unknown,
}

/// Static description of a provider loaded by a runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub capabilities: Value,
    #[serde(default)]
    pub models: Vec<Value>,
}

/// Runner connection summary in `Snapshot.runner` and `runner` WS frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerConnectionStatus {
    pub state: RunnerState,
    #[serde(default)]
    pub runner_id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub providers: Vec<ProviderInfo>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub responsive: Option<bool>,
}

/// Per-runner record in `Snapshot.runners`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerRecord {
    pub id: String,
    pub backend: String,
    pub home: bool,
    #[serde(default)]
    pub runner_id: Option<String>,
    #[serde(default)]
    pub sandbox_ref: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub state: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub image_version: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// AgentFlow hold state (`af.hold` / `af.projects[].hold`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfHoldState {
    #[serde(rename = "gen")]
    pub generation: u64,
    pub mode: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub drained: Option<bool>,
}

/// AgentFlow card state (`af.cards`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfCard {
    pub key: String,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    pub card_state: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub refused: Option<String>,
    #[serde(default)]
    pub cleanup: Option<Value>,
    #[serde(default)]
    pub aborting_since: Option<u64>,
}

/// Active attempt summary within `AfRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfAttempt {
    pub task: String,
    pub n: u64,
}

/// Lock diagnostics within `AfRun`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfRunLock {
    pub held: bool,
    #[serde(default)]
    pub pid: Option<u64>,
    #[serde(default)]
    pub verb: Option<String>,
    #[serde(default)]
    pub age_s: Option<f64>,
}

/// Waiting state diagnostics within `AfRun`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfRunWaiting {
    pub kind: String,
    #[serde(default)]
    pub since: Option<f64>,
    #[serde(default)]
    pub retry_at: Option<f64>,
    #[serde(default)]
    pub retries: Option<u64>,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
}

/// AgentFlow run entry (`af.runs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfRun {
    pub run: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub desired: Option<String>,
    pub card_state: String,
    #[serde(default)]
    pub worktree: Option<String>,
    #[serde(default)]
    pub attempt: Option<AfAttempt>,
    #[serde(default)]
    pub lock: Option<AfRunLock>,
    #[serde(default)]
    pub cleanup: Option<Value>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub actions: Option<Vec<Value>>,
    #[serde(default)]
    pub waiting: Option<AfRunWaiting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
}

/// AgentFlow start request row projected from `af status --board`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfRequestRow {
    pub request_id: String,
    pub state: String,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
}

/// AgentFlow PR row projected from `af status --board` (`prs[].sha` for QA requests).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfPrRow {
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub number: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
}

/// Per-project AgentFlow state (`af.projects`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfProjectState {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub kit: Option<Value>,
    #[serde(default)]
    pub cards: Vec<AfCard>,
    #[serde(default)]
    pub runs: Vec<AfRun>,
    #[serde(default)]
    pub requests: Vec<AfRequestRow>,
    #[serde(default)]
    pub prs: Option<Vec<Value>>,
    #[serde(default)]
    pub capacity: Option<Value>,
    #[serde(default)]
    pub hold: Option<AfHoldState>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub recovery: Option<Value>,
    #[serde(default)]
    pub state_root: Option<String>,
    #[serde(default)]
    pub state_root_mismatch: Option<bool>,
}

impl AfProjectState {
    /// Parses projected PR rows (`prs[].{run, sha, number, url}`) from the `af` snapshot.
    pub fn pr_rows(&self) -> Vec<AfPrRow> {
        self.prs
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| serde_json::from_value::<AfPrRow>(v.clone()).ok())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Server-projected AgentFlow state (`Snapshot.af`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfState {
    #[serde(default)]
    pub state_root: Option<String>,
    #[serde(default)]
    pub host_state_root: Option<String>,
    #[serde(default)]
    pub state_root_mismatch: Option<bool>,
    #[serde(default)]
    pub state_root_warning: Option<String>,
    #[serde(default)]
    pub hold: Option<AfHoldState>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub recovery: Option<Value>,
    #[serde(default)]
    pub presets: Option<Vec<Value>>,
    #[serde(default)]
    pub unregistered_scopes: Option<Vec<Value>>,
    #[serde(default)]
    pub projects: Vec<AfProjectState>,
    #[serde(default)]
    pub cards: Vec<AfCard>,
    #[serde(default)]
    pub runs: Vec<AfRun>,
    #[serde(default)]
    pub requests: Vec<AfRequestRow>,
}

impl AfState {
    /// Looks up the PR head commit SHA for a given `af` run strictly from the `af` projection.
    pub fn pr_sha_for_run(&self, run_id: &str) -> Option<String> {
        for proj in &self.projects {
            for pr in proj.pr_rows() {
                if pr.run.as_deref() == Some(run_id)
                    && let Some(sha) = pr.sha.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    return Some(sha.to_string());
                }
            }
        }
        None
    }
}

/// Raw persisted event envelope from `/ws` `events` batches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawEventEnvelope {
    pub seq: u64,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub ts: String,
}

/// Reason reported in a `/ws` `resync` frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResyncReason {
    Gap,
    TooFarBehind,
    ServerRestarted,
    ProjectionUpdated,
    #[serde(other)]
    Unknown,
}

/// Structured error payload inside `/ws` `error` frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerErrorInfo {
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    #[serde(default)]
    pub retryable: Option<bool>,
}

/// Client-to-server control messages on `/ws`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsClientMessage {
    Subscribe {
        #[serde(rename = "fromSeq")]
        from_seq: u64,
        #[serde(rename = "sessionIds", skip_serializing_if = "Option::is_none")]
        session_ids: Option<Vec<String>>,
        #[serde(rename = "agentEvents", skip_serializing_if = "Option::is_none")]
        agent_events: Option<bool>,
    },
    Unsubscribe,
    Ping {
        id: String,
    },
}

/// Server-to-client messages on `/ws`; unknown message types decode into `Unknown`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsServerMessage {
    Hello {
        #[serde(rename = "protocolVersion")]
        protocol_version: u32,
        #[serde(rename = "serverVersion")]
        server_version: String,
        seq: u64,
    },
    Events {
        events: Vec<RawEventEnvelope>,
    },
    Resync {
        reason: ResyncReason,
        seq: u64,
    },
    Runner {
        runner: RunnerConnectionStatus,
        #[serde(default)]
        runners: Option<Vec<RunnerRecord>>,
    },
    Update {
        update: Value,
    },
    Inbox {
        items: Vec<InboxItem>,
        #[serde(default, rename = "afInboxVersion")]
        af_inbox_version: Option<Value>,
    },
    BotEvent {
        event: Value,
    },
    Pong {
        id: String,
    },
    Error {
        error: ServerErrorInfo,
    },
    #[serde(other)]
    Unknown,
}

/// Response from `GET /api/health`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub ok: bool,
    pub name: String,
    pub version: String,
    pub uptime_sec: f64,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub host_mode: Option<HostMode>,
}

/// Scope selector sent to `POST /api/sessions/:id/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DiffScope {
    Session,
    Turn {
        #[serde(rename = "turnId")]
        turn_id: String,
    },
    Uncommitted,
    Compare {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
}

/// File change classification in `DiffFile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffChange {
    Add,
    Modify,
    Delete,
    Rename,
}

/// One changed file in `DiffResult.files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    pub path: String,
    #[serde(default)]
    pub previous_path: Option<String>,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
    #[serde(default)]
    pub binary: bool,
    pub patch: String,
}

/// Turn checkpoint summary in `DiffResult.turns`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffTurn {
    pub id: String,
    pub index: u64,
    pub label: String,
    pub at: String,
}

/// Comparison baseline metadata for `compare` scope diffs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffAgainst {
    pub session_id: String,
    pub index: u64,
    pub at: String,
}

/// Response from `POST /api/sessions/:id/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffResult {
    pub scope: DiffScope,
    #[serde(default)]
    pub files: Vec<DiffFile>,
    #[serde(default)]
    pub turns: Vec<DiffTurn>,
    #[serde(default)]
    pub against: Option<DiffAgainst>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileEntry {
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileListResponse {
    pub root: String,
    #[serde(default)]
    pub entries: Vec<SessionFileEntry>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileContentResponse {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGitStatusFile {
    pub path: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGitStatusResponse {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub ahead: u64,
    #[serde(default)]
    pub behind: u64,
    #[serde(default)]
    pub files: Vec<SessionGitStatusFile>,
}
