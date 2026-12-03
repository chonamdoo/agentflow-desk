use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::fmt::Write as _;
use std::future::Future;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_desk_db::qa_summary_read::{ScopedQaQueryStats, resolve_bot_qa_readable_project_ids};
use af_desk_db::rusqlite::types::ValueRef;
use af_desk_db::rusqlite::{Connection, OptionalExtension, ToSql};
use af_desk_db::{DbError, DeskDb};
use af_skill_bundle::qa_summary::{
    QaAttemptInput, QaAttemptState, QaIntegrity, QaOverallVerdict, QaPlatform, QaRequestInput,
    QaRequestState, QaRequestSummary, QaTestResultInput, QaVerdict, build_qa_request_summary,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use http::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body as _, Incoming};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};
use uuid::Uuid;

use crate::auth::tokens_equal;
use crate::providers::{CodexCodeModeExperiment, ReadOnlyMcpAttachment, SupportedProvider};
use crate::routes_batch1::run_db;
use crate::routes_batch2::af_cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::routes_batch4::mcp_endpoint::redact_mcp_output;

/// Canonical MCP server name for the per-turn read-only project brief server.
pub const READONLY_BRIEF_SERVER_NAME: &str = "afdesk_ro";

/// Environment variable name used by Codex to pass the per-turn bearer token without exposing it in argv.
pub const READONLY_BRIEF_TOKEN_ENV_VAR: &str = "AFDESK_RO_TOKEN";

/// Tool name for the aggregated project brief tool.
pub const TOOL_GET_PROJECT_BRIEF: &str = "get_project_brief";

/// Tool name for reading the latest scoped QA status for a project.
pub const TOOL_GET_QA_STATUS: &str = "get_qa_status";

/// Tool name for listing open inbox items for a project.
pub const TOOL_LIST_INCOMPLETE_ITEMS: &str = "list_incomplete_items";

/// Tool name for reading AF core runs and sealed receipt status for a project.
pub const TOOL_GET_AF_RUNS: &str = "get_af_runs";

/// Closed list of read-only tools exposed by `afdesk_ro`.
pub const READONLY_BRIEF_TOOLS: [&str; 4] = [
    TOOL_GET_PROJECT_BRIEF,
    TOOL_GET_QA_STATUS,
    TOOL_LIST_INCOMPLETE_ITEMS,
    TOOL_GET_AF_RUNS,
];

/// Schema identifier emitted by `get_project_brief`.
pub const PROJECT_BRIEF_SCHEMA_VERSION: &str = "afdesk.project-brief/1";

/// Schema identifier emitted by `get_qa_status`.
pub const QA_STATUS_SCHEMA_VERSION: &str = "afdesk.qa-status/1";

/// Schema identifier emitted by `list_incomplete_items`.
pub const INCOMPLETE_ITEMS_SCHEMA_VERSION: &str = "afdesk.incomplete-items/1";

/// Schema identifier emitted by `get_af_runs`.
pub const AF_RUNS_SCHEMA_VERSION: &str = "afdesk.af-runs/1";

/// Default B-class staleness threshold in seconds (24 hours) for project brief sources.
pub const DEFAULT_BRIEF_STALE_AFTER_SECS: i64 = 24 * 60 * 60;

/// Default B-class per-turn call cap for `afdesk_ro`.
pub const MAX_READONLY_CALLS_PER_TURN: usize = 6;

const MCP_PATH: &str = "/mcp";
const MCP_PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";
const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 8;
const MAX_INCOMPLETE_ITEMS_LIMIT: usize = 20;
const MAX_PROJECT_ID_LEN: usize = 128;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(5);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(10);
const PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-11-25"];
const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const JSONRPC_PARSE_ERROR: i64 = -32700;
const JSONRPC_INVALID_REQUEST: i64 = -32600;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;

/// Health and freshness status of a single project brief source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceStatus {
    Ok,
    Empty,
    Stale,
    Error,
    Unknown,
}

/// Structured error attached to a failing project brief source envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceError {
    pub code: String,
    pub message: String,
}

impl SourceError {
    /// Creates a new `SourceError` from a machine code and message.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Standardized source envelope shared across all four `afdesk_ro` tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceEnvelope {
    pub status: SourceStatus,
    pub observed_at: String,
    pub error: Option<SourceError>,
    pub evidence_refs: Vec<String>,
    pub data: Value,
}

/// Authorized registered project target returned by `ProjectBriefBackend::check_project_readable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectReadTarget {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

/// Latest scoped QA summary paired with its timestamp and strict all-required-PASS flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectQaBrief {
    pub summary: QaRequestSummary,
    pub updated_at: Option<String>,
    pub qa_all_required_pass: bool,
}

/// Authorization decision for reading a project's QA status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectQaAccess {
    Allowed,
    Forbidden,
}

/// Result of reading the latest scoped QA state for a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectQaReadResult {
    pub access: ProjectQaAccess,
    pub brief: Option<ProjectQaBrief>,
    pub stats: ScopedQaQueryStats,
}

/// Open inbox item projection exposed by `list_incomplete_items` and `get_project_brief`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenInboxItem {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub priority: String,
    pub notify: String,
    pub title: String,
    pub request_id: Option<String>,
    pub session_id: Option<String>,
    pub updated_at: String,
}

/// Sealed `af_run` deliverable receipt metadata from `bot_deliverables`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SealedAfRunReceipt {
    pub deliverable_id: String,
    pub af_run_id: String,
    pub sealed_sha256: String,
    pub artifact_sha256: Option<String>,
    pub sealed_at: Option<String>,
}

/// Outcome of reading `af status --project <id> --board`.
#[derive(Debug, Clone, PartialEq)]
pub enum AfBoardReadOutcome {
    Board(Value),
    Unparseable(SourceError),
    Failed(SourceError),
}

/// Pure read-only backend abstraction backing `ReadOnlyBriefMcpServer`.
pub trait ProjectBriefBackend: Send + Sync {
    /// Checks `project.read` scope and non-archived registration for `(bot_id, project_id)`.
    fn check_project_readable(
        &self,
        bot_id: &str,
        project_id: &str,
    ) -> Result<Option<ProjectReadTarget>, SourceError>;

    /// Reads the latest scoped QA request without mutating leases or reading artifacts.
    fn read_latest_qa(
        &self,
        bot_id: &str,
        project_id: &str,
    ) -> Result<ProjectQaReadResult, SourceError>;

    /// Lists open `inbox_items` for `(bot_id, project_id)` up to `limit` (clamped to `1..=20`).
    fn list_open_inbox_items(
        &self,
        bot_id: &str,
        project_id: &str,
        limit: usize,
    ) -> Result<Option<Vec<OpenInboxItem>>, SourceError>;

    /// Reads sealed `af_run` deliverable receipts matching `af_run_ids`.
    fn list_sealed_af_run_receipts(
        &self,
        af_run_ids: &[String],
    ) -> Result<BTreeMap<String, SealedAfRunReceipt>, SourceError>;

    /// Executes `af status --project <id> --board` in read-only mode without `data_dir` fallback.
    fn read_af_board<'a>(
        &'a self,
        project: &'a ProjectReadTarget,
    ) -> Pin<Box<dyn Future<Output = AfBoardReadOutcome> + Send + 'a>>;
}

/// Configurable B-class tuning parameters for `ReadOnlyBriefMcpServer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOnlyBriefMcpConfig {
    pub stale_after_secs: i64,
    pub max_calls_per_turn: usize,
}

impl Default for ReadOnlyBriefMcpConfig {
    fn default() -> Self {
        Self {
            stale_after_secs: DEFAULT_BRIEF_STALE_AFTER_SECS,
            max_calls_per_turn: MAX_READONLY_CALLS_PER_TURN,
        }
    }
}

/// Ground-truth server-side audit record for a single `afdesk_ro` tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadOnlyMcpCallRecord {
    pub tool_name: String,
    pub project_id: Option<String>,
    pub outcome: String,
    pub duration_ms: u64,
    pub source_statuses: BTreeMap<String, SourceStatus>,
}

/// Default `DeskDb` + `af` CLI read-only backend for `ReadOnlyBriefMcpServer`.
pub struct DeskProjectBriefBackend {
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    af_timeout: Option<Duration>,
    af_state_root: Option<PathBuf>,
}

impl DeskProjectBriefBackend {
    /// Creates a read-only backend bound to `db` and `data_dir`.
    pub fn new(db: Arc<DeskDb>, data_dir: PathBuf) -> Self {
        Self {
            db,
            data_dir,
            af_timeout: None,
            af_state_root: None,
        }
    }

    /// Overrides the timeout used when invoking `af status --board`.
    pub fn with_af_timeout(mut self, timeout: Duration) -> Self {
        self.af_timeout = Some(timeout);
        self
    }

    /// Overrides `AGENT_FLOW_STATE_ROOT` passed to `af status --board`.
    pub fn with_af_state_root(mut self, state_root: PathBuf) -> Self {
        self.af_state_root = Some(state_root);
        self
    }
}

fn parse_project_scope(scope_json: &str, registered: &BTreeSet<String>) -> BTreeSet<String> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(scope_json) else {
        return BTreeSet::new();
    };
    let mut allowed = BTreeSet::new();
    if map.get("allRegistered").and_then(Value::as_bool) == Some(true) {
        allowed.extend(registered.iter().cloned());
        return allowed;
    }
    if let Some(pid) = map.get("projectId").and_then(Value::as_str)
        && registered.contains(pid)
    {
        allowed.insert(pid.to_string());
    }
    if let Some(arr) = map.get("projectIds").and_then(Value::as_array) {
        for item in arr {
            if let Some(pid) = item.as_str()
                && registered.contains(pid)
            {
                allowed.insert(pid.to_string());
            }
        }
    }
    allowed
}

fn resolve_canonical_bot_id_opt(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<String>, DbError> {
    conn.query_row(
        "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 LIMIT 1",
        [bot_id],
        |r| r.get(0),
    )
    .optional()
    .map_err(DbError::from)
}

/// Computes `(capability scope) intersect (active non-archived projects)` on a SQLite connection.
pub fn resolve_bot_capability_project_ids(
    conn: &Connection,
    bot_id: &str,
    capability: &str,
) -> Result<BTreeSet<String>, DbError> {
    let mut registered = BTreeSet::new();
    {
        let mut stmt = conn.prepare("SELECT id FROM projects WHERE archived_at IS NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows {
            registered.insert(row?);
        }
    }
    if registered.is_empty() {
        return Ok(BTreeSet::new());
    }
    let Some(canonical_bot_id) = resolve_canonical_bot_id_opt(conn, bot_id)? else {
        return Ok(BTreeSet::new());
    };
    let mut readable = BTreeSet::new();
    let mut stmt = conn.prepare(
        "SELECT scope_json FROM bot_capabilities WHERE bot_id = ?1 AND capability = ?2",
    )?;
    let rows = stmt.query_map([&canonical_bot_id, capability], |r| r.get::<_, String>(0))?;
    for row in rows {
        let scope_json = row?;
        readable.extend(parse_project_scope(&scope_json, &registered));
    }
    Ok(readable)
}

/// Computes `(project.read scope) intersect (active non-archived projects)` on a SQLite connection.
pub fn resolve_bot_project_readable_ids(
    conn: &Connection,
    bot_id: &str,
) -> Result<BTreeSet<String>, DbError> {
    resolve_bot_capability_project_ids(conn, bot_id, "project.read")
}

fn parse_required_platforms(raw_json: &str) -> Vec<QaPlatform> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .filter_map(QaPlatform::parse)
        .collect()
}

fn parse_string_list(raw_json: Option<&str>) -> Vec<String> {
    let Some(raw) = raw_json else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect()
}

fn parse_test_results(raw_json: Option<&str>) -> Vec<QaTestResultInput> {
    let Some(raw) = raw_json else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(status) = obj
            .get("status")
            .or_else(|| obj.get("verdict"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        out.push(QaTestResultInput {
            id: id.to_string(),
            status: status.to_string(),
        });
    }
    out
}

fn sqlite_table_exists(conn: &Connection, table: &str) -> Result<bool, DbError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [table],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn read_optional_timestamp_cell(val: ValueRef<'_>) -> Option<String> {
    match val {
        ValueRef::Null => None,
        ValueRef::Text(bytes) => {
            let text = String::from_utf8_lossy(bytes).trim().to_string();
            (!text.is_empty()).then_some(text)
        }
        ValueRef::Integer(n) => {
            let secs = if n.abs() >= 100_000_000_000 {
                n / 1000
            } else {
                n
            };
            DateTime::<Utc>::from_timestamp(secs, 0)
                .map(|dt| dt.to_rfc3339())
                .or_else(|| Some(n.to_string()))
        }
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Blob(_) => None,
    }
}

fn db_err_to_source(err: DbError) -> SourceError {
    SourceError::new("db_read_error", err.to_string())
}

type QaLatestRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

type QaAttemptRow = (
    String,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl ProjectBriefBackend for DeskProjectBriefBackend {
    fn check_project_readable(
        &self,
        bot_id: &str,
        project_id: &str,
    ) -> Result<Option<ProjectReadTarget>, SourceError> {
        self.db
            .with_conn(|conn| {
                let readable = resolve_bot_project_readable_ids(conn, bot_id)?;
                if !readable.contains(project_id) {
                    return Ok(None);
                }
                let row: Option<(String, String, String)> = conn
                    .query_row(
                        "SELECT id, name, path FROM projects WHERE id = ?1 AND archived_at IS NULL LIMIT 1",
                        [project_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                Ok(row.map(|(id, name, path)| ProjectReadTarget {
                    id,
                    name,
                    path: PathBuf::from(path),
                }))
            })
            .map_err(db_err_to_source)
    }

    fn read_latest_qa(
        &self,
        bot_id: &str,
        project_id: &str,
    ) -> Result<ProjectQaReadResult, SourceError> {
        self.db
            .with_conn(|conn| {
                let readable = resolve_bot_qa_readable_project_ids(conn, bot_id)?;
                if !readable.contains(project_id) {
                    return Ok(ProjectQaReadResult {
                        access: ProjectQaAccess::Forbidden,
                        brief: None,
                        stats: ScopedQaQueryStats::default(),
                    });
                }

                let mut stats = ScopedQaQueryStats::default();
                let req_row: Option<QaLatestRow> = conn
                    .query_row(
                        "SELECT request_id, commit_sha, suite_id, suite_version, \
                         required_platforms_json, state, approved_at, updated_at \
                         FROM qa_requests WHERE project_id = ?1 \
                         ORDER BY created_at DESC, rowid DESC LIMIT 1",
                        [project_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                            ))
                        },
                    )
                    .optional()?;

                let Some((
                    found_id,
                    commit_sha,
                    suite_id,
                    suite_version,
                    required_platforms_json,
                    state_raw,
                    approved_at,
                    updated_at,
                )) = req_row
                else {
                    return Ok(ProjectQaReadResult {
                        access: ProjectQaAccess::Allowed,
                        brief: None,
                        stats,
                    });
                };

                let Some(request_state) = QaRequestState::parse(&state_raw) else {
                    return Err(DbError::Conflict {
                        code: "invalid_qa_request_state",
                        message: format!("Unknown QA request state '{state_raw}'"),
                    });
                };

                stats.attempts_queries = 1;
                let mut stmt = conn.prepare(
                    "SELECT platform, attempt, state, verdict, code, built_commit_sha, \
                     required_test_ids_json, tests_json, result_sha256, failed_step, summary_json \
                     FROM qa_attempts WHERE request_id = ?1 ORDER BY platform ASC, attempt DESC",
                )?;
                let attempt_rows = stmt.query_map([&found_id], |r| {
                    Ok::<QaAttemptRow, af_desk_db::rusqlite::Error>((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                    ))
                })?;

                let mut attempts = Vec::new();
                for row in attempt_rows {
                    let (
                        plat_raw,
                        attempt,
                        att_state_raw,
                        verdict_raw,
                        code,
                        built_commit_sha,
                        req_tests_raw,
                        tests_raw,
                        result_sha256,
                        failed_step,
                        summary_raw,
                    ) = row?;
                    let Some(platform) = QaPlatform::parse(&plat_raw) else {
                        continue;
                    };
                    attempts.push(QaAttemptInput {
                        platform,
                        attempt,
                        state: QaAttemptState::parse(&att_state_raw),
                        verdict: verdict_raw.as_deref().map(QaVerdict::parse),
                        code,
                        built_commit_sha,
                        required_test_ids: parse_string_list(req_tests_raw.as_deref()),
                        tests: parse_test_results(tests_raw.as_deref()),
                        result_sha256,
                        has_failed_step: failed_step
                            .as_deref()
                            .is_some_and(|s| !s.trim().is_empty()),
                        has_summary_payload: summary_raw
                            .as_deref()
                            .is_some_and(|s| !s.trim().is_empty()),
                    });
                }

                let summary = build_qa_request_summary(&QaRequestInput {
                    request_id: found_id,
                    commit_sha,
                    suite_id,
                    suite_version,
                    required_platforms: parse_required_platforms(&required_platforms_json),
                    request_state,
                    execution_approved: approved_at
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty()),
                    attempts,
                });
                let qa_all_required_pass =
                    matches!(summary.overall.verdict, QaOverallVerdict::Pass)
                        && !summary.platforms.is_empty()
                        && summary.platforms.iter().all(|p| {
                            p.state == QaAttemptState::Reported
                                && p.verdict == Some(QaVerdict::Pass)
                                && p.integrity == QaIntegrity::Ok
                        });

                Ok(ProjectQaReadResult {
                    access: ProjectQaAccess::Allowed,
                    brief: Some(ProjectQaBrief {
                        summary,
                        updated_at,
                        qa_all_required_pass,
                    }),
                    stats,
                })
            })
            .map_err(db_err_to_source)
    }

    fn list_open_inbox_items(
        &self,
        bot_id: &str,
        project_id: &str,
        limit: usize,
    ) -> Result<Option<Vec<OpenInboxItem>>, SourceError> {
        let clamped = limit.clamp(1, MAX_INCOMPLETE_ITEMS_LIMIT);
        self.db
            .with_conn(|conn| {
                let readable = resolve_bot_project_readable_ids(conn, bot_id)?;
                if !readable.contains(project_id) {
                    return Ok(None);
                }
                let mut stmt = conn.prepare(
                    "SELECT id, kind, status, priority, notify, title, request_id, session_id, updated_at \
                     FROM inbox_items WHERE status = 'open' AND project_id = ?1 \
                     ORDER BY updated_at DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(
                    af_desk_db::rusqlite::params![project_id, clamped as i64],
                    |r| {
                        Ok(OpenInboxItem {
                            id: r.get(0)?,
                            kind: r.get(1)?,
                            status: r.get(2)?,
                            priority: r.get(3)?,
                            notify: r.get(4)?,
                            title: r.get(5)?,
                            request_id: r.get(6)?,
                            session_id: r.get(7)?,
                            updated_at: r.get(8)?,
                        })
                    },
                )?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok(Some(items))
            })
            .map_err(db_err_to_source)
    }

    fn list_sealed_af_run_receipts(
        &self,
        af_run_ids: &[String],
    ) -> Result<BTreeMap<String, SealedAfRunReceipt>, SourceError> {
        let unique_ids: Vec<String> = af_run_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(ToString::to_string)
            .collect();
        if unique_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        self.db
            .with_conn(|conn| {
                if !sqlite_table_exists(conn, "bot_deliverables")? {
                    return Ok(BTreeMap::new());
                }
                let placeholders = (0..unique_ids.len())
                    .map(|idx| format!("?{}", idx + 1))
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut out = BTreeMap::new();

                let direct_sql = format!(
                    "SELECT deliverable_id, external_effect_ref, sealed_sha256, artifact_sha256, sealed_at \
                     FROM bot_deliverables \
                     WHERE type = 'af_run' \
                       AND receipt_state = 'SEALED' \
                       AND superseded_by IS NULL \
                       AND sealed_sha256 IS NOT NULL \
                       AND trim(sealed_sha256) != '' \
                       AND external_effect_ref IN ({placeholders})"
                );
                let mut params_vec: Vec<&dyn ToSql> = Vec::with_capacity(unique_ids.len());
                for id in &unique_ids {
                    params_vec.push(id);
                }
                let mut stmt = conn.prepare(&direct_sql)?;
                let rows = stmt.query_map(af_desk_db::rusqlite::params_from_iter(params_vec), |r| {
                    let deliverable_id: String = r.get(0)?;
                    let af_run_id: String = r.get(1)?;
                    let sealed_sha256: String = r.get(2)?;
                    let artifact_sha256: Option<String> = r.get(3)?;
                    let sealed_at = read_optional_timestamp_cell(r.get_ref(4)?);
                    Ok(SealedAfRunReceipt {
                        deliverable_id,
                        af_run_id,
                        sealed_sha256,
                        artifact_sha256,
                        sealed_at,
                    })
                })?;
                for row in rows {
                    let receipt = row?;
                    out.entry(receipt.af_run_id.clone()).or_insert(receipt);
                }

                let missing: Vec<String> = unique_ids
                    .into_iter()
                    .filter(|id| !out.contains_key(id))
                    .collect();
                if !missing.is_empty() && sqlite_table_exists(conn, "af_delegations")? {
                    let join_placeholders = (0..missing.len())
                        .map(|idx| format!("?{}", idx + 1))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let join_sql = format!(
                        "SELECT d.deliverable_id, del.af_run_id, d.sealed_sha256, d.artifact_sha256, d.sealed_at \
                         FROM bot_deliverables d \
                         INNER JOIN af_delegations del ON del.run_id = d.run_id AND del.step_id = d.step_id \
                         WHERE d.type = 'af_run' \
                           AND d.receipt_state = 'SEALED' \
                           AND d.superseded_by IS NULL \
                           AND d.sealed_sha256 IS NOT NULL \
                           AND trim(d.sealed_sha256) != '' \
                           AND del.af_run_id IN ({join_placeholders})"
                    );
                    let mut join_params: Vec<&dyn ToSql> = Vec::with_capacity(missing.len());
                    for id in &missing {
                        join_params.push(id);
                    }
                    let mut join_stmt = conn.prepare(&join_sql)?;
                    let join_rows = join_stmt.query_map(
                        af_desk_db::rusqlite::params_from_iter(join_params),
                        |r| {
                            let deliverable_id: String = r.get(0)?;
                            let af_run_id: String = r.get(1)?;
                            let sealed_sha256: String = r.get(2)?;
                            let artifact_sha256: Option<String> = r.get(3)?;
                            let sealed_at = read_optional_timestamp_cell(r.get_ref(4)?);
                            Ok(SealedAfRunReceipt {
                                deliverable_id,
                                af_run_id,
                                sealed_sha256,
                                artifact_sha256,
                                sealed_at,
                            })
                        },
                    )?;
                    for row in join_rows {
                        let receipt = row?;
                        out.entry(receipt.af_run_id.clone()).or_insert(receipt);
                    }
                }
                Ok(out)
            })
            .map_err(db_err_to_source)
    }

    fn read_af_board<'a>(
        &'a self,
        project: &'a ProjectReadTarget,
    ) -> Pin<Box<dyn Future<Output = AfBoardReadOutcome> + Send + 'a>> {
        Box::pin(async move {
            if !project.path.is_dir() {
                return AfBoardReadOutcome::Failed(SourceError::new(
                    "project_path_unavailable",
                    "Registered project directory does not exist",
                ));
            }
            let argv = vec![
                "status".to_string(),
                "--project".to_string(),
                project.id.clone(),
                "--board".to_string(),
            ];
            let result = invoke_af_with_options(AfInvokeOptions {
                home_dir: &self.data_dir,
                cwd: &project.path,
                argv: &argv,
                kind: AfCallKind::Read,
                human: false,
                timeout_override: self.af_timeout,
                kill_grace_override: None,
                state_root_override: self.af_state_root.as_deref(),
                publish_credential: None,
            })
            .await;
            match result {
                Err(err) => AfBoardReadOutcome::Failed(SourceError::new(err.code, err.message)),
                Ok(out) if out.timed_out => AfBoardReadOutcome::Failed(SourceError::new(
                    "af_timeout",
                    "af status --board timed out",
                )),
                Ok(out) if out.code != Some(0) => {
                    let detail = out.stderr.trim();
                    let msg = if detail.is_empty() {
                        format!("af status --board exited with code {:?}", out.code)
                    } else {
                        format!("af status --board exited with code {:?}: {detail}", out.code)
                    };
                    AfBoardReadOutcome::Failed(SourceError::new("af_exit_nonzero", msg))
                }
                Ok(out) => match serde_json::from_str::<Value>(&out.stdout) {
                    Ok(board) if board.is_object() => AfBoardReadOutcome::Board(board),
                    Ok(_) => AfBoardReadOutcome::Unparseable(SourceError::new(
                        "af_invalid_board_shape",
                        "af status --board returned a non-object JSON payload",
                    )),
                    Err(err) => AfBoardReadOutcome::Unparseable(SourceError::new(
                        "af_parse_error",
                        format!("Failed to parse af status --board JSON: {err}"),
                    )),
                },
            }
        })
    }
}

/// RAII handle for a Desk-generated `0600` Claude `--mcp-config` file that deletes itself on drop.
#[derive(Debug)]
pub struct TempMcpConfigFile {
    path: PathBuf,
}

impl TempMcpConfigFile {
    /// Creates a `0600` temporary MCP config JSON file pointing to `server_name`, `url`, and `token`.
    pub fn create(
        dir: &Path,
        server_name: &str,
        url: &str,
        token: &str,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let file_name = format!("afdesk-ro-mcp-{}.json", Uuid::new_v4());
        let path = dir.join(file_name);
        let payload = json!({
            "mcpServers": {
                server_name: {
                    "type": "http",
                    "url": url,
                    "headers": {
                        "Authorization": format!("Bearer {token}"),
                    },
                },
            },
        });
        let bytes = serde_json::to_vec(&payload)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path)?;
        use std::io::Write as _;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(Self { path })
    }

    /// Returns the filesystem path of the temporary MCP config file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempMcpConfigFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum TurnSlot {
    Pending,
    Open { calls: usize },
    Closed,
}

/// Shared handle allowing a turn controller to open or close the `afdesk_ro` turn gate.
#[derive(Clone)]
pub struct ReadOnlyTurnGate(Arc<ReadOnlyShared>);

impl ReadOnlyTurnGate {
    /// Opens the turn gate so tool calls are accepted.
    pub fn open(&self) {
        self.0.open();
    }

    /// Closes the turn gate so subsequent tool calls are rejected.
    pub fn close(&self) {
        self.0.close();
    }

    /// Returns a snapshot of all tool calls recorded on this server.
    pub fn audit_snapshot(&self) -> Vec<ReadOnlyMcpCallRecord> {
        self.0.audit_snapshot()
    }
}

struct ReadOnlyShared {
    bot_id: String,
    token: String,
    port: u16,
    config: ReadOnlyBriefMcpConfig,
    backend: Arc<dyn ProjectBriefBackend>,
    turn_slot: Mutex<TurnSlot>,
    audit_log: Mutex<Vec<ReadOnlyMcpCallRecord>>,
}

/// Hardened per-turn loopback HTTP MCP server (`afdesk_ro`) exposing read-only project brief tools.
pub struct ReadOnlyBriefMcpServer {
    shared: Arc<ReadOnlyShared>,
    accept_task: JoinHandle<()>,
}

impl Drop for ReadOnlyBriefMcpServer {
    fn drop(&mut self) {
        self.shared.close();
        self.accept_task.abort();
    }
}

impl ReadOnlyBriefMcpServer {
    /// Starts a per-turn `afdesk_ro` loopback MCP server with default B-class thresholds.
    pub async fn start(
        bot_id: String,
        backend: Arc<dyn ProjectBriefBackend>,
    ) -> std::io::Result<Self> {
        Self::start_with_config(bot_id, backend, ReadOnlyBriefMcpConfig::default()).await
    }

    /// Starts a per-turn `afdesk_ro` loopback MCP server with explicit configuration.
    pub async fn start_with_config(
        bot_id: String,
        backend: Arc<dyn ProjectBriefBackend>,
        config: ReadOnlyBriefMcpConfig,
    ) -> std::io::Result<Self> {
        let token = random_bearer_token()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(ReadOnlyShared {
            bot_id,
            token,
            port,
            config,
            backend,
            turn_slot: Mutex::new(TurnSlot::Pending),
            audit_log: Mutex::new(Vec::new()),
        });
        let accept_task = tokio::spawn(accept_connections(listener, Arc::clone(&shared)));
        Ok(Self {
            shared,
            accept_task,
        })
    }

    /// Returns the loopback URL (`http://127.0.0.1:<port>/mcp`).
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}{MCP_PATH}", self.shared.port)
    }

    /// Returns the bound loopback TCP port.
    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// Returns the per-turn 32-byte random hex bearer token.
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// Opens the turn gate so `tools/call` requests are permitted.
    pub fn open(&self) {
        self.shared.open();
    }

    /// Closes the turn gate so further `tools/call` requests are rejected.
    pub fn close(&self) {
        self.shared.close();
    }

    /// Returns a clonable handle to control the turn gate and read the audit log.
    pub fn turn_gate(&self) -> ReadOnlyTurnGate {
        ReadOnlyTurnGate(Arc::clone(&self.shared))
    }

    /// Returns the ground-truth list of all tool calls handled by this server.
    pub fn audit_snapshot(&self) -> Vec<ReadOnlyMcpCallRecord> {
        self.shared.audit_snapshot()
    }

    /// Writes a `0600` Claude `--mcp-config` file bound to this server with RAII cleanup.
    pub fn write_claude_mcp_config(&self, dir: &Path) -> std::io::Result<TempMcpConfigFile> {
        TempMcpConfigFile::create(dir, READONLY_BRIEF_SERVER_NAME, &self.url(), self.token())
    }

    /// Builds a `ReadOnlyMcpAttachment` suitable for `TurnRequest::readonly_mcp`.
    pub fn to_attachment(
        &self,
        mcp_config_path: Option<PathBuf>,
        codex_code_mode: Option<CodexCodeModeExperiment>,
    ) -> ReadOnlyMcpAttachment {
        ReadOnlyMcpAttachment {
            url: self.url(),
            token: self.shared.token.clone(),
            server_name: READONLY_BRIEF_SERVER_NAME.to_string(),
            allowed_tool_names: READONLY_BRIEF_TOOLS
                .iter()
                .map(|name| (*name).to_string())
                .collect(),
            mcp_config_path,
            codex_code_mode,
        }
    }

    /// Returns the ACP `mcpServers` entry JSON object for AGY sessions.
    pub fn acp_server_entry(&self) -> Value {
        json!({
            "type": "http",
            "name": READONLY_BRIEF_SERVER_NAME,
            "url": self.url(),
            "headers": [
                { "name": "Authorization", "value": format!("Bearer {}", self.shared.token) }
            ],
        })
    }
}

/// Active per-turn `afdesk_ro` server and optional Claude config guard bound to one bot pass.
pub struct ActiveReadOnlyMcpSession {
    pub server: ReadOnlyBriefMcpServer,
    pub attachment: ReadOnlyMcpAttachment,
    _claude_config_guard: Option<TempMcpConfigFile>,
}

impl Drop for ActiveReadOnlyMcpSession {
    fn drop(&mut self) {
        self.server.close();
    }
}

/// Starts a per-turn `afdesk_ro` MCP server for `bot_id` when not estopped and `project.read` is granted.
pub async fn maybe_start_readonly_brief_mcp_for_bot(
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    bot_id: &str,
    provider: SupportedProvider,
) -> Option<ActiveReadOnlyMcpSession> {
    let bid = bot_id.trim().to_string();
    if bid.is_empty() {
        return None;
    }
    let bid_for_db = bid.clone();
    let eligible = run_db(&db, move |db| {
        let (estop, _, _) = db.get_estop_state()?;
        if estop {
            return Ok(false);
        }
        db.with_conn(|conn| Ok(!resolve_bot_project_readable_ids(conn, &bid_for_db)?.is_empty()))
    })
    .await
    .ok()
    .unwrap_or(false);
    if !eligible {
        return None;
    }
    let backend = Arc::new(DeskProjectBriefBackend::new(db, data_dir.clone()));
    let server = ReadOnlyBriefMcpServer::start(bid, backend).await.ok()?;
    server.open();
    let claude_config_guard = match provider {
        SupportedProvider::Claude => server.write_claude_mcp_config(&data_dir.join("tmp")).ok()?,
        SupportedProvider::Codex | SupportedProvider::Agy => {
            let attachment = server.to_attachment(None, None);
            return Some(ActiveReadOnlyMcpSession {
                server,
                attachment,
                _claude_config_guard: None,
            });
        }
    };
    let config_path = claude_config_guard.path().to_path_buf();
    let attachment = server.to_attachment(Some(config_path), None);
    Some(ActiveReadOnlyMcpSession {
        server,
        attachment,
        _claude_config_guard: Some(claude_config_guard),
    })
}

fn random_bearer_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

async fn accept_connections(listener: TcpListener, shared: Arc<ReadOnlyShared>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    continue;
                };
                if connections.len() >= MAX_CONNECTIONS {
                    continue;
                }
                let shared = Arc::clone(&shared);
                connections.spawn(async move {
                    let service = hyper::service::service_fn(move |request| {
                        handle_request(request, Arc::clone(&shared))
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEADER_READ_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

type McpResponse = Response<Full<Bytes>>;

async fn handle_request(
    request: Request<Incoming>,
    shared: Arc<ReadOnlyShared>,
) -> Result<McpResponse, Infallible> {
    if let Err(status) = admit_request(&request, &shared) {
        if status != StatusCode::PAYLOAD_TOO_LARGE {
            discard_body(request.into_body()).await;
        }
        let mut rejection = status_response(status);
        if status == StatusCode::METHOD_NOT_ALLOWED {
            rejection
                .headers_mut()
                .insert(ALLOW, http::HeaderValue::from_static("POST"));
        }
        return Ok(rejection);
    }
    let limited = Limited::new(request.into_body(), MAX_REQUEST_BODY_BYTES).collect();
    let body = match tokio::time::timeout(BODY_READ_TIMEOUT, limited).await {
        Err(_) => return Ok(status_response(StatusCode::REQUEST_TIMEOUT)),
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(err)) if err.downcast_ref::<LengthLimitError>().is_some() => {
            return Ok(status_response(StatusCode::PAYLOAD_TOO_LARGE));
        }
        Ok(Err(_)) => return Ok(status_response(StatusCode::BAD_REQUEST)),
    };
    Ok(shared.respond(&body).await)
}

async fn discard_body(body: Incoming) {
    let mut limited = Limited::new(body, MAX_REQUEST_BODY_BYTES);
    let drain = async { while let Some(Ok(_)) = limited.frame().await {} };
    let _ = tokio::time::timeout(BODY_READ_TIMEOUT, drain).await;
}

fn is_loopback_host(host: &str, port: u16) -> bool {
    let Some((name, host_port)) = host.rsplit_once(':') else {
        return false;
    };
    host_port.parse::<u16>() == Ok(port)
        && (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
}

fn admit_request(request: &Request<Incoming>, shared: &ReadOnlyShared) -> Result<(), StatusCode> {
    if request.uri().path() != MCP_PATH {
        return Err(StatusCode::NOT_FOUND);
    }
    let headers = request.headers();
    let mut hosts = headers.get_all(HOST).iter();
    let host = hosts.next().and_then(|value| value.to_str().ok());
    let single_loopback_host =
        hosts.next().is_none() && host.is_some_and(|host| is_loopback_host(host, shared.port));
    if !single_loopback_host || headers.contains_key(ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if !bearer.is_some_and(|candidate| tokens_equal(candidate, &shared.token)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if request.method() != Method::POST {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    let unsupported_version = headers
        .get(MCP_PROTOCOL_VERSION_HEADER)
        .is_some_and(|value| {
            !value
                .to_str()
                .is_ok_and(|version| PROTOCOL_VERSIONS.contains(&version))
        });
    if unsupported_version {
        return Err(StatusCode::BAD_REQUEST);
    }
    if request.body().size_hint().lower() > MAX_REQUEST_BODY_BYTES as u64 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(())
}

fn status_response(status: StatusCode) -> McpResponse {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = status;
    response
}

fn json_response(status: StatusCode, body: &Value) -> McpResponse {
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    response
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn invalid_request() -> McpResponse {
    json_response(
        StatusCode::BAD_REQUEST,
        &rpc_error(
            Value::Null,
            JSONRPC_INVALID_REQUEST,
            "Expected one JSON-RPC 2.0 message",
        ),
    )
}

fn is_request_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn is_valid_response(message: &Map<String, Value>) -> bool {
    match (message.get("result"), message.get("error")) {
        (Some(result), None) => result.is_object() && message.get("id").is_some_and(is_request_id),
        (None, Some(Value::Object(error))) => {
            error
                .get("code")
                .is_some_and(|code| code.is_i64() || code.is_u64())
                && error.get("message").is_some_and(Value::is_string)
                && message
                    .get("id")
                    .is_none_or(|id| id.is_null() || is_request_id(id))
        }
        _ => false,
    }
}

fn structured_tool_result(payload: Value, is_error: bool) -> Value {
    let safe_structured = redact_mcp_output(payload);
    let text = serde_json::to_string(&safe_structured).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": safe_structured,
        "isError": is_error,
    })
}

fn source_envelope_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "status": {
                "type": "string",
                "enum": ["ok", "empty", "stale", "error", "unknown"],
            },
            "observedAt": { "type": "string" },
            "error": {
                "type": ["object", "null"],
                "properties": {
                    "code": { "type": "string" },
                    "message": { "type": "string" },
                },
                "required": ["code", "message"],
                "additionalProperties": false,
            },
            "evidenceRefs": {
                "type": "array",
                "items": { "type": "string" },
            },
            "data": { "type": "object" },
        },
        "required": ["status", "observedAt", "error", "evidenceRefs", "data"],
        "additionalProperties": false,
    })
}

/// Returns the canonical `tools/list` definitions for the `afdesk_ro` server.
pub fn readonly_brief_tool_definitions() -> Vec<Value> {
    let envelope = source_envelope_schema();
    vec![
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "description": "Read a consolidated, server-scoped read-only brief (QA, open work items, and AF core runs) for a single registered project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "projectId": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": MAX_PROJECT_ID_LEN,
                        "description": "Registered project identifier within this bot's project.read scope.",
                    },
                },
                "required": ["projectId"],
                "additionalProperties": false,
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "const": PROJECT_BRIEF_SCHEMA_VERSION },
                    "projectId": { "type": "string" },
                    "observedAt": { "type": "string" },
                    "sources": {
                        "type": "object",
                        "properties": {
                            "qa": envelope,
                            "work": envelope,
                            "afCore": envelope,
                        },
                        "required": ["qa", "work", "afCore"],
                        "additionalProperties": false,
                    },
                    "derived": {
                        "type": "object",
                        "properties": {
                            "qaAllRequiredPass": { "type": "boolean" },
                            "incompleteCount": { "type": "integer", "minimum": 0 },
                            "verifiedDoneRuns": { "type": "integer", "minimum": 0 },
                            "unverifiedRuns": { "type": "integer", "minimum": 0 },
                        },
                        "required": [
                            "qaAllRequiredPass",
                            "incompleteCount",
                            "verifiedDoneRuns",
                            "unverifiedRuns",
                        ],
                        "additionalProperties": false,
                    },
                },
                "required": ["schema", "projectId", "observedAt", "sources", "derived"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": TOOL_GET_QA_STATUS,
            "description": "Read the latest server-scoped mobile QA status for a single registered project without mutating leases or reading artifacts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "projectId": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": MAX_PROJECT_ID_LEN,
                        "description": "Registered project identifier within this bot's project.read scope.",
                    },
                },
                "required": ["projectId"],
                "additionalProperties": false,
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "const": QA_STATUS_SCHEMA_VERSION },
                    "projectId": { "type": "string" },
                    "observedAt": { "type": "string" },
                    "qa": envelope,
                    "qaAllRequiredPass": { "type": "boolean" },
                },
                "required": ["schema", "projectId", "observedAt", "qa", "qaAllRequiredPass"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": TOOL_LIST_INCOMPLETE_ITEMS,
            "description": "List open inbox items for a single registered project within this bot's project.read scope.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "projectId": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": MAX_PROJECT_ID_LEN,
                        "description": "Registered project identifier within this bot's project.read scope.",
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_INCOMPLETE_ITEMS_LIMIT,
                        "description": "Maximum open items to return (1..=20, default 20).",
                    },
                },
                "required": ["projectId"],
                "additionalProperties": false,
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "const": INCOMPLETE_ITEMS_SCHEMA_VERSION },
                    "projectId": { "type": "string" },
                    "observedAt": { "type": "string" },
                    "work": envelope,
                    "incompleteCount": { "type": "integer", "minimum": 0 },
                },
                "required": ["schema", "projectId", "observedAt", "work", "incompleteCount"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": TOOL_GET_AF_RUNS,
            "description": "Read AF core board runs and sealed deliverable verification status for a single registered project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "projectId": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": MAX_PROJECT_ID_LEN,
                        "description": "Registered project identifier within this bot's project.read scope.",
                    },
                },
                "required": ["projectId"],
                "additionalProperties": false,
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "const": AF_RUNS_SCHEMA_VERSION },
                    "projectId": { "type": "string" },
                    "observedAt": { "type": "string" },
                    "afCore": envelope,
                    "verifiedDoneRuns": { "type": "integer", "minimum": 0 },
                    "unverifiedRuns": { "type": "integer", "minimum": 0 },
                },
                "required": [
                    "schema",
                    "projectId",
                    "observedAt",
                    "afCore",
                    "verifiedDoneRuns",
                    "unverifiedRuns",
                ],
                "additionalProperties": false,
            },
        }),
    ]
}

fn reject_unknown_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match args.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("unknown argument `{key}`")),
        None => Ok(()),
    }
}

fn parse_project_id_arg(args: &Map<String, Value>) -> Result<String, String> {
    let Some(raw) = args.get("projectId").and_then(Value::as_str) else {
        return Err("`projectId` must be a non-empty string".to_string());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PROJECT_ID_LEN {
        return Err(format!(
            "`projectId` must be between 1 and {MAX_PROJECT_ID_LEN} characters"
        ));
    }
    Ok(trimmed.to_string())
}

fn parse_optional_limit_arg(args: &Map<String, Value>) -> Result<usize, String> {
    let Some(raw) = args.get("limit") else {
        return Ok(MAX_INCOMPLETE_ITEMS_LIMIT);
    };
    let Some(val) = raw.as_u64() else {
        return Err(format!(
            "`limit` must be an integer between 1 and {MAX_INCOMPLETE_ITEMS_LIMIT}"
        ));
    };
    if val < 1 || val > MAX_INCOMPLETE_ITEMS_LIMIT as u64 {
        return Err(format!(
            "`limit` must be an integer between 1 and {MAX_INCOMPLETE_ITEMS_LIMIT}"
        ));
    }
    Ok(val as usize)
}

fn is_stale_timestamp(timestamp: Option<&str>, now: DateTime<Utc>, stale_after_secs: i64) -> bool {
    let Some(raw) = timestamp.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    let age_secs = now.signed_duration_since(parsed.with_timezone(&Utc)).num_seconds();
    age_secs > stale_after_secs
}

fn extract_board_runs_and_requests<'a>(
    board: &'a Value,
    project_id: &str,
) -> Option<(&'a [Value], Vec<Value>, Option<&'a str>)> {
    if let Some(runs) = board.get("runs").and_then(Value::as_array) {
        let requests = board
            .get("requests")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let observed = board
            .get("observedAt")
            .or_else(|| board.get("observed_at"))
            .or_else(|| board.get("updatedAt"))
            .or_else(|| board.get("updated_at"))
            .and_then(Value::as_str);
        return Some((runs.as_slice(), requests, observed));
    }
    let projects = board.get("projects").and_then(Value::as_array)?;
    let entry = projects.iter().find(|p| {
        p.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id == project_id)
    })?;
    let nested = entry.get("board")?;
    let runs = nested.get("runs").and_then(Value::as_array)?;
    let requests = nested
        .get("requests")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let observed = nested
        .get("observedAt")
        .or_else(|| nested.get("observed_at"))
        .and_then(Value::as_str);
    Some((runs.as_slice(), requests, observed))
}

fn read_qa_envelope(
    backend: &dyn ProjectBriefBackend,
    bot_id: &str,
    project_id: &str,
    now: DateTime<Utc>,
    observed_at: &str,
    stale_after_secs: i64,
) -> (SourceEnvelope, bool) {
    match backend.read_latest_qa(bot_id, project_id) {
        Err(err) => (
            SourceEnvelope {
                status: SourceStatus::Error,
                observed_at: observed_at.to_string(),
                error: Some(err),
                evidence_refs: Vec::new(),
                data: json!({}),
            },
            false,
        ),
        Ok(res) if res.access == ProjectQaAccess::Forbidden => (
            SourceEnvelope {
                status: SourceStatus::Error,
                observed_at: observed_at.to_string(),
                error: Some(SourceError::new(
                    "qa_read_forbidden",
                    "Bot lacks qa.read capability for this project",
                )),
                evidence_refs: Vec::new(),
                data: json!({
                    "stats": {
                        "attemptsQueries": res.stats.attempts_queries,
                        "artifactsQueries": res.stats.artifacts_queries,
                    }
                }),
            },
            false,
        ),
        Ok(res) => match res.brief {
            None => (
                SourceEnvelope {
                    status: SourceStatus::Empty,
                    observed_at: observed_at.to_string(),
                    error: None,
                    evidence_refs: Vec::new(),
                    data: json!({ "latest": Value::Null }),
                },
                false,
            ),
            Some(brief) => {
                let mut evidence_refs = vec![format!("qa:{}", brief.summary.request_id)];
                for platform in &brief.summary.platforms {
                    if let Some(sha) = platform.evidence.result_sha256.as_deref()
                        && !sha.trim().is_empty()
                    {
                        evidence_refs.push(format!("sha256:{sha}"));
                    }
                }
                let stale = is_stale_timestamp(brief.updated_at.as_deref(), now, stale_after_secs);
                let status = if stale {
                    SourceStatus::Stale
                } else {
                    SourceStatus::Ok
                };
                let qa_all_required_pass = status == SourceStatus::Ok && brief.qa_all_required_pass;
                let summary_val = serde_json::to_value(&brief.summary).unwrap_or_else(|_| json!({}));
                let data = json!({
                    "latest": summary_val,
                    "updatedAt": brief.updated_at,
                });
                (
                    SourceEnvelope {
                        status,
                        observed_at: observed_at.to_string(),
                        error: None,
                        evidence_refs,
                        data,
                    },
                    qa_all_required_pass,
                )
            }
        },
    }
}

fn read_work_envelope(
    backend: &dyn ProjectBriefBackend,
    bot_id: &str,
    project_id: &str,
    limit: usize,
    now: DateTime<Utc>,
    observed_at: &str,
    stale_after_secs: i64,
) -> (SourceEnvelope, usize) {
    match backend.list_open_inbox_items(bot_id, project_id, limit) {
        Err(err) => (
            SourceEnvelope {
                status: SourceStatus::Error,
                observed_at: observed_at.to_string(),
                error: Some(err),
                evidence_refs: Vec::new(),
                data: json!({}),
            },
            0,
        ),
        Ok(None) => (
            SourceEnvelope {
                status: SourceStatus::Error,
                observed_at: observed_at.to_string(),
                error: Some(SourceError::new(
                    "project_not_readable",
                    "Project is outside bot project.read scope",
                )),
                evidence_refs: Vec::new(),
                data: json!({}),
            },
            0,
        ),
        Ok(Some(items)) if items.is_empty() => (
            SourceEnvelope {
                status: SourceStatus::Empty,
                observed_at: observed_at.to_string(),
                error: None,
                evidence_refs: Vec::new(),
                data: json!({ "items": [], "count": 0 }),
            },
            0,
        ),
        Ok(Some(items)) => {
            let count = items.len();
            let evidence_refs: Vec<String> = items
                .iter()
                .map(|item| format!("inbox:{}", item.id))
                .collect();
            let latest_ts = items
                .iter()
                .map(|item| item.updated_at.as_str())
                .max();
            let status = if is_stale_timestamp(latest_ts, now, stale_after_secs) {
                SourceStatus::Stale
            } else {
                SourceStatus::Ok
            };
            let items_val = serde_json::to_value(&items).unwrap_or_else(|_| json!([]));
            (
                SourceEnvelope {
                    status,
                    observed_at: observed_at.to_string(),
                    error: None,
                    evidence_refs,
                    data: json!({ "items": items_val, "count": count }),
                },
                count,
            )
        }
    }
}

async fn read_af_core_envelope(
    backend: &dyn ProjectBriefBackend,
    project: &ProjectReadTarget,
    now: DateTime<Utc>,
    observed_at: &str,
    stale_after_secs: i64,
) -> (SourceEnvelope, usize, usize) {
    let board = match backend.read_af_board(project).await {
        AfBoardReadOutcome::Failed(err) => {
            return (
                SourceEnvelope {
                    status: SourceStatus::Error,
                    observed_at: observed_at.to_string(),
                    error: Some(err),
                    evidence_refs: Vec::new(),
                    data: json!({}),
                },
                0,
                0,
            );
        }
        AfBoardReadOutcome::Unparseable(err) => {
            return (
                SourceEnvelope {
                    status: SourceStatus::Unknown,
                    observed_at: observed_at.to_string(),
                    error: Some(err),
                    evidence_refs: Vec::new(),
                    data: json!({}),
                },
                0,
                0,
            );
        }
        AfBoardReadOutcome::Board(board) => board,
    };

    let Some((raw_runs, raw_requests, board_ts)) =
        extract_board_runs_and_requests(&board, &project.id)
    else {
        return (
            SourceEnvelope {
                status: SourceStatus::Unknown,
                observed_at: observed_at.to_string(),
                error: Some(SourceError::new(
                    "af_board_missing_runs",
                    "AF board payload does not contain a runs array for this project",
                )),
                evidence_refs: Vec::new(),
                data: json!({}),
            },
            0,
            0,
        );
    };

    if raw_runs.is_empty() && raw_requests.is_empty() {
        return (
            SourceEnvelope {
                status: SourceStatus::Empty,
                observed_at: observed_at.to_string(),
                error: None,
                evidence_refs: Vec::new(),
                data: json!({ "runs": [], "requests": [] }),
            },
            0,
            0,
        );
    }

    let run_ids: Vec<String> = raw_runs
        .iter()
        .filter_map(|r| r.get("run").and_then(Value::as_str).map(ToString::to_string))
        .collect();
    let receipts = match backend.list_sealed_af_run_receipts(&run_ids) {
        Ok(map) => map,
        Err(err) => {
            return (
                SourceEnvelope {
                    status: SourceStatus::Error,
                    observed_at: observed_at.to_string(),
                    error: Some(err),
                    evidence_refs: Vec::new(),
                    data: json!({}),
                },
                0,
                0,
            );
        }
    };

    let stale = is_stale_timestamp(board_ts, now, stale_after_secs);
    let status = if stale {
        SourceStatus::Stale
    } else {
        SourceStatus::Ok
    };

    let mut verified_done_runs = 0usize;
    let mut unverified_runs = 0usize;
    let mut evidence_refs = Vec::new();
    let mut runs_out = Vec::with_capacity(raw_runs.len());

    for raw_run in raw_runs {
        let run_id = raw_run
            .get("run")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let desired = raw_run.get("desired").and_then(Value::as_str);
        let card_state = raw_run.get("card_state").and_then(Value::as_str);
        let origin = raw_run.get("origin").and_then(Value::as_str);
        let waiting_on = raw_run.get("waiting_on").and_then(Value::as_str);
        let sealed = receipts.get(run_id);
        let is_verified_done = status == SourceStatus::Ok
            && desired == Some("done")
            && sealed.is_some();

        if !run_id.is_empty() {
            evidence_refs.push(format!("af_run:{run_id}"));
        }
        let (evidence, sealed_json) = if is_verified_done {
            verified_done_runs += 1;
            if let Some(rec) = sealed {
                evidence_refs.push(format!(
                    "deliverable:{}:{}",
                    rec.deliverable_id, rec.sealed_sha256
                ));
            }
            (
                "sealed_receipt",
                sealed.and_then(|r| serde_json::to_value(r).ok()).unwrap_or(Value::Null),
            )
        } else {
            unverified_runs += 1;
            ("board_only_unverified", Value::Null)
        };

        runs_out.push(json!({
            "run": run_id,
            "desired": desired,
            "cardState": card_state,
            "origin": origin,
            "waitingOn": waiting_on,
            "verified": is_verified_done,
            "evidence": evidence,
            "sealedReceipt": sealed_json,
        }));
    }

    (
        SourceEnvelope {
            status,
            observed_at: observed_at.to_string(),
            error: None,
            evidence_refs,
            data: json!({
                "runs": runs_out,
                "requests": raw_requests,
            }),
        },
        verified_done_runs,
        unverified_runs,
    )
}

impl ReadOnlyShared {
    fn open(&self) {
        let mut slot = self.turn_slot.lock().unwrap_or_else(|err| err.into_inner());
        if matches!(*slot, TurnSlot::Pending) {
            *slot = TurnSlot::Open { calls: 0 };
        }
    }

    fn close(&self) {
        let mut slot = self.turn_slot.lock().unwrap_or_else(|err| err.into_inner());
        *slot = TurnSlot::Closed;
    }

    fn reserve_call_slot(&self) -> Result<(), (&'static str, &'static str)> {
        let mut slot = self.turn_slot.lock().unwrap_or_else(|err| err.into_inner());
        match &mut *slot {
            TurnSlot::Pending => Err((
                "turn_not_started",
                "This turn has not started yet. Tool call rejected.",
            )),
            TurnSlot::Closed => Err((
                "turn_ended",
                "This turn has already ended. Tool call rejected.",
            )),
            TurnSlot::Open { calls } => {
                if *calls >= self.config.max_calls_per_turn {
                    return Err((
                        "call_cap_reached",
                        "Read-only brief tool call limit reached for this turn.",
                    ));
                }
                *calls += 1;
                Ok(())
            }
        }
    }

    fn record_audit(&self, record: ReadOnlyMcpCallRecord) {
        let mut log = self.audit_log.lock().unwrap_or_else(|err| err.into_inner());
        log.push(record);
    }

    fn audit_snapshot(&self) -> Vec<ReadOnlyMcpCallRecord> {
        self.audit_log
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    async fn respond(&self, body: &[u8]) -> McpResponse {
        let Ok(message) = serde_json::from_slice::<Value>(body) else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(Value::Null, JSONRPC_PARSE_ERROR, "Parse error"),
            );
        };
        let Some(message) = message
            .as_object()
            .filter(|object| object.get("jsonrpc").and_then(Value::as_str) == Some("2.0"))
        else {
            return invalid_request();
        };
        let Some(method) = message.get("method") else {
            return if is_valid_response(message) {
                status_response(StatusCode::ACCEPTED)
            } else {
                invalid_request()
            };
        };
        let Some(method) = method.as_str() else {
            return invalid_request();
        };
        let params = message.get("params");
        if params.is_some_and(|params| !params.is_object()) {
            return invalid_request();
        }
        let Some(id) = message.get("id") else {
            return status_response(StatusCode::ACCEPTED);
        };
        if !is_request_id(id) {
            return invalid_request();
        }
        let params = params.unwrap_or(&Value::Null);
        let reply = match self.dispatch(method, params).await {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, text)) => rpc_error(id.clone(), code, &text),
        };
        json_response(StatusCode::OK, &reply)
    }

    async fn dispatch(&self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.initialize_result(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": readonly_brief_tool_definitions() })),
            "tools/call" => self.call_tool(params).await,
            other => Err((
                JSONRPC_METHOD_NOT_FOUND,
                format!("Method not found: {other}"),
            )),
        }
    }

    fn initialize_result(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str);
        let version = requested
            .filter(|version| PROTOCOL_VERSIONS.contains(version))
            .unwrap_or(LATEST_PROTOCOL_VERSION);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": {
                "name": READONLY_BRIEF_SERVER_NAME,
                "title": "AgentFlow Desk read-only project brief",
                "version": env!("CARGO_PKG_VERSION"),
            },
        })
    }

    async fn call_tool(&self, params: &Value) -> Result<Value, (i64, String)> {
        let started = Instant::now();
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !READONLY_BRIEF_TOOLS.contains(&name) {
            return Err((JSONRPC_INVALID_PARAMS, format!("Unknown tool: {name}")));
        }

        let arguments = params.get("arguments").unwrap_or(&Value::Null);
        let Some(args_map) = arguments.as_object() else {
            let err_payload = json!({
                "code": "invalid_arguments",
                "message": "arguments must be a JSON object",
            });
            self.record_audit(ReadOnlyMcpCallRecord {
                tool_name: name.to_string(),
                project_id: None,
                outcome: "invalid_arguments".to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                source_statuses: BTreeMap::new(),
            });
            return Ok(structured_tool_result(err_payload, true));
        };

        let allowed_keys: &[&str] = if name == TOOL_LIST_INCOMPLETE_ITEMS {
            &["projectId", "limit"]
        } else {
            &["projectId"]
        };
        if let Err(problem) = reject_unknown_keys(args_map, allowed_keys) {
            let err_payload = json!({
                "code": "invalid_arguments",
                "message": problem,
            });
            self.record_audit(ReadOnlyMcpCallRecord {
                tool_name: name.to_string(),
                project_id: args_map
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                outcome: "invalid_arguments".to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                source_statuses: BTreeMap::new(),
            });
            return Ok(structured_tool_result(err_payload, true));
        }

        let project_id = match parse_project_id_arg(args_map) {
            Ok(pid) => pid,
            Err(problem) => {
                let err_payload = json!({
                    "code": "invalid_arguments",
                    "message": problem,
                });
                self.record_audit(ReadOnlyMcpCallRecord {
                    tool_name: name.to_string(),
                    project_id: None,
                    outcome: "invalid_arguments".to_string(),
                    duration_ms: started.elapsed().as_millis() as u64,
                    source_statuses: BTreeMap::new(),
                });
                return Ok(structured_tool_result(err_payload, true));
            }
        };

        let limit = if name == TOOL_LIST_INCOMPLETE_ITEMS {
            match parse_optional_limit_arg(args_map) {
                Ok(n) => n,
                Err(problem) => {
                    let err_payload = json!({
                        "code": "invalid_arguments",
                        "message": problem,
                    });
                    self.record_audit(ReadOnlyMcpCallRecord {
                        tool_name: name.to_string(),
                        project_id: Some(project_id),
                        outcome: "invalid_arguments".to_string(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        source_statuses: BTreeMap::new(),
                    });
                    return Ok(structured_tool_result(err_payload, true));
                }
            }
        } else {
            MAX_INCOMPLETE_ITEMS_LIMIT
        };

        if let Err((code, message)) = self.reserve_call_slot() {
            let err_payload = json!({
                "code": code,
                "message": message,
                "projectId": project_id,
            });
            self.record_audit(ReadOnlyMcpCallRecord {
                tool_name: name.to_string(),
                project_id: Some(project_id),
                outcome: code.to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                source_statuses: BTreeMap::new(),
            });
            return Ok(structured_tool_result(err_payload, true));
        }

        let project = match self
            .backend
            .check_project_readable(&self.bot_id, &project_id)
        {
            Ok(Some(target)) => target,
            Ok(None) => {
                let err_payload = json!({
                    "code": "project_not_readable",
                    "message": "Project is unregistered, archived, or outside bot project.read scope",
                    "projectId": project_id,
                });
                self.record_audit(ReadOnlyMcpCallRecord {
                    tool_name: name.to_string(),
                    project_id: Some(project_id),
                    outcome: "project_not_readable".to_string(),
                    duration_ms: started.elapsed().as_millis() as u64,
                    source_statuses: BTreeMap::new(),
                });
                return Ok(structured_tool_result(err_payload, true));
            }
            Err(err) => {
                let err_payload = json!({
                    "code": err.code,
                    "message": err.message,
                    "projectId": project_id,
                });
                self.record_audit(ReadOnlyMcpCallRecord {
                    tool_name: name.to_string(),
                    project_id: Some(project_id),
                    outcome: "backend_error".to_string(),
                    duration_ms: started.elapsed().as_millis() as u64,
                    source_statuses: BTreeMap::new(),
                });
                return Ok(structured_tool_result(err_payload, true));
            }
        };

        let now = Utc::now();
        let observed_at = now.to_rfc3339();
        let stale_after_secs = self.config.stale_after_secs;
        let mut source_statuses = BTreeMap::new();

        let payload = match name {
            TOOL_GET_PROJECT_BRIEF => {
                let (qa, qa_all_required_pass) = read_qa_envelope(
                    self.backend.as_ref(),
                    &self.bot_id,
                    &project.id,
                    now,
                    &observed_at,
                    stale_after_secs,
                );
                let (work, incomplete_count) = read_work_envelope(
                    self.backend.as_ref(),
                    &self.bot_id,
                    &project.id,
                    MAX_INCOMPLETE_ITEMS_LIMIT,
                    now,
                    &observed_at,
                    stale_after_secs,
                );
                let (af_core, verified_done_runs, unverified_runs) = read_af_core_envelope(
                    self.backend.as_ref(),
                    &project,
                    now,
                    &observed_at,
                    stale_after_secs,
                )
                .await;
                source_statuses.insert("qa".to_string(), qa.status);
                source_statuses.insert("work".to_string(), work.status);
                source_statuses.insert("afCore".to_string(), af_core.status);
                json!({
                    "schema": PROJECT_BRIEF_SCHEMA_VERSION,
                    "projectId": project.id,
                    "observedAt": observed_at,
                    "sources": {
                        "qa": qa,
                        "work": work,
                        "afCore": af_core,
                    },
                    "derived": {
                        "qaAllRequiredPass": qa_all_required_pass,
                        "incompleteCount": incomplete_count,
                        "verifiedDoneRuns": verified_done_runs,
                        "unverifiedRuns": unverified_runs,
                    },
                })
            }
            TOOL_GET_QA_STATUS => {
                let (qa, qa_all_required_pass) = read_qa_envelope(
                    self.backend.as_ref(),
                    &self.bot_id,
                    &project.id,
                    now,
                    &observed_at,
                    stale_after_secs,
                );
                source_statuses.insert("qa".to_string(), qa.status);
                json!({
                    "schema": QA_STATUS_SCHEMA_VERSION,
                    "projectId": project.id,
                    "observedAt": observed_at,
                    "qa": qa,
                    "qaAllRequiredPass": qa_all_required_pass,
                })
            }
            TOOL_LIST_INCOMPLETE_ITEMS => {
                let (work, incomplete_count) = read_work_envelope(
                    self.backend.as_ref(),
                    &self.bot_id,
                    &project.id,
                    limit,
                    now,
                    &observed_at,
                    stale_after_secs,
                );
                source_statuses.insert("work".to_string(), work.status);
                json!({
                    "schema": INCOMPLETE_ITEMS_SCHEMA_VERSION,
                    "projectId": project.id,
                    "observedAt": observed_at,
                    "work": work,
                    "incompleteCount": incomplete_count,
                })
            }
            TOOL_GET_AF_RUNS => {
                let (af_core, verified_done_runs, unverified_runs) = read_af_core_envelope(
                    self.backend.as_ref(),
                    &project,
                    now,
                    &observed_at,
                    stale_after_secs,
                )
                .await;
                source_statuses.insert("afCore".to_string(), af_core.status);
                json!({
                    "schema": AF_RUNS_SCHEMA_VERSION,
                    "projectId": project.id,
                    "observedAt": observed_at,
                    "afCore": af_core,
                    "verifiedDoneRuns": verified_done_runs,
                    "unverifiedRuns": unverified_runs,
                })
            }
            other => return Err((JSONRPC_INVALID_PARAMS, format!("Unknown tool: {other}"))),
        };

        self.record_audit(ReadOnlyMcpCallRecord {
            tool_name: name.to_string(),
            project_id: Some(project.id),
            outcome: "ok".to_string(),
            duration_ms: started.elapsed().as_millis() as u64,
            source_statuses,
        });
        Ok(structured_tool_result(payload, false))
    }
}
