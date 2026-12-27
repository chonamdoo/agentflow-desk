use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use af_desk_db::{DeskDb, TurnRecord};
use bytes::Bytes;
use http::StatusCode;
use http::header::{CACHE_CONTROL, HeaderValue};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::disk_guard::{DiskGuard, MIN_FREE_DISK_BYTES};
use crate::providers::SupportedProvider;
use crate::routes_batch1::run_db;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-server/src/turn_budget_diagnostics.rs, its export in lib.rs, its call sites in features/read_api/sessions.rs and routes_batch2/mod.rs, AfCliCapabilityProbe::cached_version() in features/af_cli/cli_capabilities.rs (and its unit test), the /api/diagnostics/harness entries in auth.rs and mobile_project_scope.rs, the cd_g6_* tests in tests/batch1_reads.rs, and CONTRACTS.md §60 once provider CLIs natively expose bounded turn elapsed/remaining timing and read-only harness environment health or quarterly ADR-0023 §2.5/§2.6 audits confirm zero operator reliance. Restore pub(crate) on cli_output::inactivity_timeout_duration if unused elsewhere. After removal, session read payloads omit turnTiming (matching AFDESK_B_OFF=1) and GET /api/diagnostics/harness is removed (404 / route absent) without mutating DB, af ledger, or run.done.";
pub const SCHEMA_ID: &str = "afdesk.harness-diagnostics.v1";
pub const NEARING_BUDGET_NUMERATOR: u64 = 4;
pub const NEARING_BUDGET_DENOMINATOR: u64 = 5;
pub const NEARING_BUDGET_THRESHOLD_PCT: u64 = 80;
pub const DISK_LOW_THRESHOLD_BYTES: u64 = MIN_FREE_DISK_BYTES;
pub const DISK_CRITICAL_THRESHOLD_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_BUDGET_SOURCE: &str = "default_turn_timeout";
const ENV_BUDGET_SOURCE: &str = "env:AFDESK_TURN_TIMEOUT_SECS";
const QUEUED_BUDGET_SOURCE: &str = "queued_not_started";
const EXEC_STARTED_SOURCE: &str = "agent.turn.started";
const TURN_STARTED_AT_SOURCE: &str = "turn.started_at";
const AF_VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const BLOCKING_DIAG_TIMEOUT: Duration = Duration::from_secs(2);
const KILL_REAP_WAIT_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_PROBE_VERSION_BYTES: usize = 256;
const MAX_VERSION_TOKEN_BYTES: usize = 64;
const MAX_ACTIVE_TURN_SUMMARIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTurnTiming {
    pub turn_id: String,
    pub started_at_ms: i64,
    pub started_at_source: &'static str,
    pub budget_ms: Option<u64>,
    pub inactivity_budget_ms: Option<u64>,
    pub budget_source: &'static str,
    pub is_run_done_truth: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnTiming {
    pub turn_id: String,
    pub started_at_ms: i64,
    pub started_at_source: &'static str,
    pub elapsed_ms: u64,
    pub budget_ms: Option<u64>,
    pub inactivity_budget_ms: Option<u64>,
    pub remaining_ms: Option<u64>,
    pub budget_source: &'static str,
    pub nearing_budget: bool,
    pub is_run_done_truth: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDiagnosticEntry {
    pub id: &'static str,
    pub display_name: &'static str,
    pub binary_name: &'static str,
    pub disabled: bool,
    pub supports_read_only: bool,
    pub unrecorded_worker: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCliDiagnostic {
    pub available: bool,
    pub version: Option<String>,
    pub source: &'static str,
    pub timed_out: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageDiagnostic {
    pub data_dir_free_bytes: Option<u64>,
    pub temp_dir_free_bytes: Option<u64>,
    pub pressure: &'static str,
    pub disk_low_threshold_bytes: u64,
    pub disk_critical_threshold_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTurnSummary {
    pub session_id: String,
    pub turn_id: String,
    pub status: String,
    pub timing: TurnTiming,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnBudgetSummary {
    pub turn_timing_enabled: bool,
    pub budget_ms: u64,
    pub inactivity_budget_ms: u64,
    pub budget_source: &'static str,
    pub nearing_budget_threshold_pct: u64,
    pub active_turn_count: usize,
    pub nearing_budget_count: usize,
    pub active_turns_truncated: bool,
    pub active_turns: Vec<ActiveTurnSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessDiagnosticsReport {
    pub schema: &'static str,
    pub read_only: bool,
    pub is_run_done_truth: bool,
    pub class_b_off_env: &'static str,
    pub class_b_disabled: bool,
    pub unship_trigger_defined: bool,
    pub providers: Vec<ProviderDiagnosticEntry>,
    pub af_cli: AfCliDiagnostic,
    pub storage: StorageDiagnostic,
    pub turn_budget: TurnBudgetSummary,
}

#[derive(Debug, Clone)]
struct ActiveTurnRow {
    session_id: String,
    turn_id: String,
    status: String,
    started_at: String,
    exec_started_at: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct TurnBudgetConfig {
    pub budget_ms: u64,
    pub inactivity_budget_ms: u64,
    pub budget_source: &'static str,
}

pub fn is_class_b_disabled_value(raw: Option<&str>) -> bool {
    matches!(raw.map(str::trim), Some("1"))
}

pub fn is_class_b_disabled() -> bool {
    is_class_b_disabled_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

pub fn current_turn_budget_config() -> TurnBudgetConfig {
    let has_env_override = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .is_some_and(|secs| secs > 0);
    let budget_ms = u64::try_from(crate::cli_turn_types::turn_timeout_duration().as_millis())
        .unwrap_or(u64::MAX);
    let raw_inactivity_ms =
        u64::try_from(af_desk_routes::cli_output::inactivity_timeout_duration().as_millis())
            .unwrap_or(u64::MAX);
    let inactivity_budget_ms = raw_inactivity_ms.min(budget_ms);
    let budget_source = if has_env_override {
        ENV_BUDGET_SOURCE
    } else {
        DEFAULT_BUDGET_SOURCE
    };
    TurnBudgetConfig {
        budget_ms,
        inactivity_budget_ms,
        budget_source,
    }
}

fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn resolve_started_at(
    status: &str,
    turn_started_at: &str,
    exec_started_at: Option<&str>,
) -> Option<(i64, &'static str)> {
    if status != "queued"
        && let Some(raw) = exec_started_at
        && let Some(ms) = parse_rfc3339_ms(raw)
    {
        return Some((ms, EXEC_STARTED_SOURCE));
    }
    parse_rfc3339_ms(turn_started_at).map(|ms| (ms, TURN_STARTED_AT_SOURCE))
}

pub fn compute_session_turn_timing(
    turn_id: &str,
    status: &str,
    turn_started_at: &str,
    exec_started_at: Option<&str>,
    budget: TurnBudgetConfig,
) -> Option<SessionTurnTiming> {
    if status != "queued" && budget.budget_ms == 0 {
        return None;
    }
    let (started_at_ms, started_at_source) =
        resolve_started_at(status, turn_started_at, exec_started_at)?;
    if status == "queued" {
        return Some(SessionTurnTiming {
            turn_id: turn_id.to_string(),
            started_at_ms,
            started_at_source,
            budget_ms: None,
            inactivity_budget_ms: None,
            budget_source: QUEUED_BUDGET_SOURCE,
            is_run_done_truth: false,
        });
    }
    Some(SessionTurnTiming {
        turn_id: turn_id.to_string(),
        started_at_ms,
        started_at_source,
        budget_ms: Some(budget.budget_ms),
        inactivity_budget_ms: Some(budget.inactivity_budget_ms),
        budget_source: budget.budget_source,
        is_run_done_truth: false,
    })
}

pub fn compute_turn_timing(
    turn_id: &str,
    status: &str,
    turn_started_at: &str,
    exec_started_at: Option<&str>,
    now_ms: i64,
    budget: TurnBudgetConfig,
) -> Option<TurnTiming> {
    if status != "queued" && budget.budget_ms == 0 {
        return None;
    }
    let (started_at_ms, started_at_source) =
        resolve_started_at(status, turn_started_at, exec_started_at)?;
    let elapsed_ms = u64::try_from(now_ms.saturating_sub(started_at_ms)).unwrap_or(0);
    if status == "queued" {
        return Some(TurnTiming {
            turn_id: turn_id.to_string(),
            started_at_ms,
            started_at_source,
            elapsed_ms,
            budget_ms: None,
            inactivity_budget_ms: None,
            remaining_ms: None,
            budget_source: QUEUED_BUDGET_SOURCE,
            nearing_budget: false,
            is_run_done_truth: false,
        });
    }
    let remaining_ms = budget.budget_ms.saturating_sub(elapsed_ms);
    let nearing_budget = u128::from(elapsed_ms)
        .saturating_mul(u128::from(NEARING_BUDGET_DENOMINATOR))
        >= u128::from(budget.budget_ms).saturating_mul(u128::from(NEARING_BUDGET_NUMERATOR));
    Some(TurnTiming {
        turn_id: turn_id.to_string(),
        started_at_ms,
        started_at_source,
        elapsed_ms,
        budget_ms: Some(budget.budget_ms),
        inactivity_budget_ms: Some(budget.inactivity_budget_ms),
        remaining_ms: Some(remaining_ms),
        budget_source: budget.budget_source,
        nearing_budget,
        is_run_done_truth: false,
    })
}

fn active_turn_priority(status: &str) -> Option<u8> {
    match status {
        "running" => Some(0),
        "starting" => Some(1),
        "queued" => Some(2),
        _ => None,
    }
}

fn pick_active_turn(turns: &[TurnRecord]) -> Option<&TurnRecord> {
    turns
        .iter()
        .enumerate()
        .filter_map(|(idx, turn)| active_turn_priority(&turn.status).map(|prio| (prio, idx, turn)))
        .min_by_key(|(prio, idx, _)| (*prio, std::cmp::Reverse(*idx)))
        .map(|(_, _, turn)| turn)
}

fn load_exec_started_at_for_turn(db: &DeskDb, session_id: &str, turn_id: &str) -> Option<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT json_extract(payload, '$.turn.startedAt'), ts \
             FROM events \
             WHERE type = 'agent.turn.started' \
               AND session_id = ?1 \
               AND json_extract(payload, '$.turnId') = ?2 \
             ORDER BY seq DESC \
             LIMIT 1",
        )?;
        let mut rows = stmt.query(af_desk_db::rusqlite::params![session_id, turn_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let payload_ts: Option<String> = row.get(0)?;
        let event_ts: String = row.get(1)?;
        if let Some(ts) = payload_ts
            && parse_rfc3339_ms(&ts).is_some()
        {
            return Ok(Some(ts));
        }
        Ok(parse_rfc3339_ms(&event_ts).map(|_| event_ts))
    })
    .ok()
    .flatten()
}

fn load_exec_start_map(
    conn: &af_desk_db::rusqlite::Connection,
    session_ids: &[String],
) -> Result<BTreeMap<(String, String), String>, af_desk_db::DbError> {
    let mut map = BTreeMap::new();
    if session_ids.is_empty() {
        return Ok(map);
    }
    let placeholders = std::iter::repeat_n("?", session_ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT session_id, json_extract(payload, '$.turnId'), \
                json_extract(payload, '$.turn.startedAt'), ts \
         FROM events \
         WHERE type = 'agent.turn.started' \
           AND session_id IN ({placeholders}) \
         ORDER BY seq DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let params = af_desk_db::rusqlite::params_from_iter(session_ids.iter());
    let rows = stmt.query_map(params, |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (Some(sid), Some(tid), payload_ts, event_ts) = row? else {
            continue;
        };
        let key = (sid, tid);
        if map.contains_key(&key) {
            continue;
        }
        if let Some(ts) = payload_ts
            && parse_rfc3339_ms(&ts).is_some()
        {
            map.insert(key, ts);
        } else if parse_rfc3339_ms(&event_ts).is_some() {
            map.insert(key, event_ts);
        }
    }
    Ok(map)
}

pub fn compute_session_turn_timing_on_db(
    db: &DeskDb,
    session_id: &str,
    turns: &[TurnRecord],
) -> Option<SessionTurnTiming> {
    if is_class_b_disabled() {
        return None;
    }
    let chosen = pick_active_turn(turns)?;
    let exec_started_at = if chosen.status == "queued" {
        None
    } else {
        load_exec_started_at_for_turn(db, session_id, &chosen.id)
    };
    let budget = current_turn_budget_config();
    compute_session_turn_timing(
        &chosen.id,
        &chosen.status,
        &chosen.started_at,
        exec_started_at.as_deref(),
        budget,
    )
}

pub fn collect_provider_diagnostics(
    data_dir: Option<&std::path::Path>,
) -> Vec<ProviderDiagnosticEntry> {
    let disabled = data_dir
        .map(af_desk_db::read_disabled_providers)
        .unwrap_or_default();
    SupportedProvider::ALL
        .into_iter()
        .map(|provider| {
            let desc = provider.descriptor();
            ProviderDiagnosticEntry {
                id: desc.id,
                display_name: desc.display_name,
                binary_name: desc.binary_name,
                disabled: af_desk_db::is_provider_disabled(desc.id, &disabled),
                supports_read_only: crate::providers::read_only_supported(data_dir, provider),
                unrecorded_worker: desc.unrecorded_worker,
            }
        })
        .collect()
}

fn is_strict_numeric_ident(part: &str) -> bool {
    !part.is_empty()
        && part.bytes().all(|b| b.is_ascii_digit())
        && (part.len() == 1 || !part.starts_with('0'))
}

fn is_strict_prerelease_ident(part: &str) -> bool {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return false;
    }
    if part.bytes().all(|b| b.is_ascii_digit()) {
        return part.len() == 1 || !part.starts_with('0');
    }
    true
}

fn is_strict_build_ident(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_valid_version_token(token: &str) -> bool {
    if token.is_empty() || token.len() > MAX_VERSION_TOKEN_BYTES {
        return false;
    }
    if token
        .bytes()
        .any(|b| matches!(b, b'/' | b'\\' | b'@' | b'='))
    {
        return false;
    }
    let body = token
        .strip_prefix('v')
        .or_else(|| token.strip_prefix('V'))
        .unwrap_or(token);
    let (without_build, build) = match body.split_once('+') {
        Some((head, tail)) => (head, Some(tail)),
        None => (body, None),
    };
    if let Some(build_str) = build
        && (build_str.is_empty()
            || build_str.contains('+')
            || !build_str.split('.').all(is_strict_build_ident))
    {
        return false;
    }
    let (core, prerelease) = match without_build.split_once('-') {
        Some((head, tail)) => (head, Some(tail)),
        None => (without_build, None),
    };
    if let Some(pre_str) = prerelease
        && (pre_str.is_empty() || !pre_str.split('.').all(is_strict_prerelease_ident))
    {
        return false;
    }
    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if !(is_strict_numeric_ident(major)
        && is_strict_numeric_ident(minor)
        && is_strict_numeric_ident(patch))
    {
        return false;
    }
    if af_redact::contains_known_plaintext_secret_prefix(token)
        || af_redact::redact_sensitive_text(token) != token
        || af_redact::redact_sensitive_text_untruncated(token) != token
    {
        return false;
    }
    true
}

fn extract_version_token(raw: &str) -> (Option<String>, bool) {
    let first_line = raw.lines().next().unwrap_or("").trim();
    if first_line.is_empty() {
        return (None, false);
    }
    let truncated = first_line.len() > MAX_PROBE_VERSION_BYTES;
    let slice = if truncated {
        let mut end = MAX_PROBE_VERSION_BYTES;
        while end > 0 && !first_line.is_char_boundary(end) {
            end -= 1;
        }
        &first_line[..end]
    } else {
        first_line
    };
    let found = slice
        .split(|c: char| {
            c.is_ascii_whitespace()
                || matches!(c, '(' | ')' | '[' | ']' | ',' | ';' | ':' | '"' | '\'')
        })
        .find(|token| is_valid_version_token(token))
        .map(str::to_string);
    (found, truncated)
}

async fn kill_and_reap_version_probe(child: &mut tokio::process::Child, pgid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pgid) = pgid {
        let _ = af_desk_routes::process_group::signal_process_group(pgid, "KILL");
    }
    #[cfg(not(unix))]
    let _ = pgid;
    let _ = child.start_kill();
    let _ = tokio::time::timeout(KILL_REAP_WAIT_TIMEOUT, child.wait()).await;
}

async fn probe_af_cli_version_exec_until(
    exe_path: &std::path::Path,
    deadline: tokio::time::Instant,
    max_bytes: usize,
    isolation_active: bool,
) -> AfCliDiagnostic {
    let mut cmd = Command::new(exe_path);
    cmd.arg("--version")
        .env_remove("AF_HUMAN_SURFACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    crate::publish_credential::strip_publish_credential_env_with_isolation(
        &mut cmd,
        isolation_active,
    );
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_spawn = Arc::clone(&cancelled);
    let handle = tokio::runtime::Handle::current();
    let spawn_res = tokio::time::timeout_at(
        deadline,
        tokio::task::spawn_blocking(move || {
            let _enter = handle.enter();
            let spawned = cmd.spawn();
            match spawned {
                Ok(mut child) => {
                    if cancelled_spawn.load(Ordering::Acquire) {
                        let pgid = child.id();
                        let _pg_guard = af_desk_routes::process_group::ProcessGroupGuard::new(
                            pgid,
                            KILL_REAP_WAIT_TIMEOUT,
                        );
                        let _ = child.start_kill();
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "spawn cancelled",
                        ));
                    }
                    Ok(child)
                }
                Err(err) => Err(err),
            }
        }),
    )
    .await;
    let mut child = match spawn_res {
        Ok(Ok(Ok(child))) => child,
        Err(_) => {
            cancelled.store(true, Ordering::Release);
            return AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: true,
                truncated: false,
            };
        }
        _ => {
            return AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: false,
                truncated: false,
            };
        }
    };
    let pgid = child.id();
    let mut pg_guard =
        af_desk_routes::process_group::ProcessGroupGuard::new(pgid, KILL_REAP_WAIT_TIMEOUT);
    let Some(mut stdout) = child.stdout.take() else {
        kill_and_reap_version_probe(&mut child, pgid).await;
        pg_guard.disarm();
        return AfCliDiagnostic {
            available: false,
            version: None,
            source: "unavailable",
            timed_out: false,
            truncated: false,
        };
    };
    let read_fut = async {
        let mut buf = Vec::with_capacity(max_bytes.min(MAX_PROBE_VERSION_BYTES).saturating_add(1));
        let limit = u64::try_from(max_bytes.saturating_add(1)).unwrap_or(u64::MAX);
        let read_res = (&mut stdout).take(limit).read_to_end(&mut buf).await;
        drop(stdout);
        let byte_truncated = buf.len() > max_bytes;
        if byte_truncated {
            kill_and_reap_version_probe(&mut child, pgid).await;
            return (read_res, None, buf, true);
        }
        let status = child.wait().await;
        (read_res, Some(status), buf, false)
    };
    match tokio::time::timeout_at(deadline, read_fut).await {
        Err(_) => {
            kill_and_reap_version_probe(&mut child, pgid).await;
            pg_guard.disarm();
            AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: true,
                truncated: false,
            }
        }
        Ok((Ok(_), status_opt, buf, byte_truncated)) => {
            pg_guard.disarm();
            if byte_truncated {
                return AfCliDiagnostic {
                    available: false,
                    version: None,
                    source: "unavailable",
                    timed_out: false,
                    truncated: true,
                };
            }
            if let Some(Ok(status)) = status_opt
                && !status.success()
            {
                return AfCliDiagnostic {
                    available: false,
                    version: None,
                    source: "unavailable",
                    timed_out: false,
                    truncated: false,
                };
            }
            if matches!(status_opt, Some(Err(_))) {
                return AfCliDiagnostic {
                    available: false,
                    version: None,
                    source: "unavailable",
                    timed_out: false,
                    truncated: false,
                };
            }
            let text = String::from_utf8_lossy(&buf);
            let (version, line_truncated) = extract_version_token(&text);
            if line_truncated {
                return AfCliDiagnostic {
                    available: false,
                    version: None,
                    source: "unavailable",
                    timed_out: false,
                    truncated: true,
                };
            }
            AfCliDiagnostic {
                available: version.is_some(),
                version,
                source: if version_is_present_source(&text) {
                    "version_probe"
                } else {
                    "unavailable"
                },
                timed_out: false,
                truncated: false,
            }
        }
        Ok(_) => {
            kill_and_reap_version_probe(&mut child, pgid).await;
            pg_guard.disarm();
            AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: false,
                truncated: false,
            }
        }
    }
}

fn version_is_present_source(text: &str) -> bool {
    extract_version_token(text).0.is_some()
}

pub async fn probe_af_cli_readonly(
    data_dir: &std::path::Path,
    cached_version: Option<&str>,
    isolation_active: bool,
) -> AfCliDiagnostic {
    if let Some(raw_ver) = cached_version {
        let (version, truncated) = extract_version_token(raw_ver);
        if truncated {
            return AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: false,
                truncated: true,
            };
        }
        return match version {
            Some(ver) => AfCliDiagnostic {
                available: true,
                version: Some(ver),
                source: "cached_probe",
                timed_out: false,
                truncated: false,
            },
            None => AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: false,
                truncated: false,
            },
        };
    }
    let deadline = tokio::time::Instant::now() + AF_VERSION_PROBE_TIMEOUT;
    let data_dir_owned = data_dir.to_path_buf();
    let resolve_res = tokio::time::timeout_at(
        deadline,
        tokio::task::spawn_blocking(move || {
            let (af_bin_env, state_root_env) =
                af_desk_routes::af_exec::read_effective_af_env(&data_dir_owned, None)?;
            af_desk_routes::af_exec::resolve_af_executable_with_env(
                &data_dir_owned,
                None,
                af_bin_env.as_deref(),
                state_root_env.as_deref(),
            )
        }),
    )
    .await;
    let exe_path = match resolve_res {
        Ok(Ok(Ok(path))) => path,
        Err(_) => {
            return AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: true,
                truncated: false,
            };
        }
        _ => {
            return AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: false,
                truncated: false,
            };
        }
    };
    probe_af_cli_version_exec_until(
        &exe_path,
        deadline,
        MAX_PROBE_VERSION_BYTES,
        isolation_active,
    )
    .await
}

pub fn classify_storage_pressure(
    data_dir_free_bytes: Option<u64>,
    temp_dir_free_bytes: Option<u64>,
) -> &'static str {
    let min_free = match (data_dir_free_bytes, temp_dir_free_bytes) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };
    match min_free {
        None => "unknown",
        Some(bytes) if bytes < DISK_CRITICAL_THRESHOLD_BYTES => "critical",
        Some(bytes) if bytes < DISK_LOW_THRESHOLD_BYTES => "low",
        Some(_) => "ok",
    }
}

pub fn collect_storage_diagnostic(
    disk_guard: &DiskGuard,
    data_dir: &std::path::Path,
) -> StorageDiagnostic {
    let data_dir_free_bytes = disk_guard.available_bytes(data_dir).ok();
    let temp_dir_free_bytes = disk_guard.available_bytes(&std::env::temp_dir()).ok();
    let pressure = classify_storage_pressure(data_dir_free_bytes, temp_dir_free_bytes);
    StorageDiagnostic {
        data_dir_free_bytes,
        temp_dir_free_bytes,
        pressure,
        disk_low_threshold_bytes: DISK_LOW_THRESHOLD_BYTES,
        disk_critical_threshold_bytes: DISK_CRITICAL_THRESHOLD_BYTES,
    }
}

fn unknown_storage_diagnostic() -> StorageDiagnostic {
    StorageDiagnostic {
        data_dir_free_bytes: None,
        temp_dir_free_bytes: None,
        pressure: "unknown",
        disk_low_threshold_bytes: DISK_LOW_THRESHOLD_BYTES,
        disk_critical_threshold_bytes: DISK_CRITICAL_THRESHOLD_BYTES,
    }
}

fn load_active_turn_rows(db: &DeskDb) -> Result<Vec<ActiveTurnRow>, af_desk_db::DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT session_id, id, status, started_at \
             FROM turns \
             WHERE status IN ('running', 'starting', 'queued') \
             ORDER BY started_at ASC, rowid ASC",
        )?;
        let raw_rows: Vec<(String, String, String, String)> = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut session_ids = Vec::new();
        for (sid, _, status, _) in &raw_rows {
            if status != "queued" && !session_ids.iter().any(|existing| existing == sid) {
                session_ids.push(sid.clone());
            }
        }
        let exec_starts = load_exec_start_map(conn, &session_ids)?;
        Ok(raw_rows
            .into_iter()
            .map(|(session_id, turn_id, status, started_at)| {
                let exec_started_at = if status == "queued" {
                    None
                } else {
                    exec_starts
                        .get(&(session_id.clone(), turn_id.clone()))
                        .cloned()
                };
                ActiveTurnRow {
                    session_id,
                    turn_id,
                    status,
                    started_at,
                    exec_started_at,
                }
            })
            .collect())
    })
}

fn build_turn_budget_summary(
    rows: &[ActiveTurnRow],
    now_ms: i64,
    budget: TurnBudgetConfig,
    class_b_disabled: bool,
) -> TurnBudgetSummary {
    if class_b_disabled {
        return TurnBudgetSummary {
            turn_timing_enabled: false,
            budget_ms: budget.budget_ms,
            inactivity_budget_ms: budget.inactivity_budget_ms,
            budget_source: budget.budget_source,
            nearing_budget_threshold_pct: NEARING_BUDGET_THRESHOLD_PCT,
            active_turn_count: 0,
            nearing_budget_count: 0,
            active_turns_truncated: false,
            active_turns: Vec::new(),
        };
    }
    let mut active_turn_count = 0usize;
    let mut nearing_budget_count = 0usize;
    let mut active_turns = Vec::new();
    for row in rows {
        let Some(timing) = compute_turn_timing(
            &row.turn_id,
            &row.status,
            &row.started_at,
            row.exec_started_at.as_deref(),
            now_ms,
            budget,
        ) else {
            continue;
        };
        active_turn_count += 1;
        if timing.nearing_budget {
            nearing_budget_count += 1;
        }
        if active_turns.len() < MAX_ACTIVE_TURN_SUMMARIES {
            active_turns.push(ActiveTurnSummary {
                session_id: row.session_id.clone(),
                turn_id: row.turn_id.clone(),
                status: row.status.clone(),
                timing,
            });
        }
    }
    let active_turns_truncated = active_turn_count > active_turns.len();
    TurnBudgetSummary {
        turn_timing_enabled: true,
        budget_ms: budget.budget_ms,
        inactivity_budget_ms: budget.inactivity_budget_ms,
        budget_source: budget.budget_source,
        nearing_budget_threshold_pct: NEARING_BUDGET_THRESHOLD_PCT,
        active_turn_count,
        nearing_budget_count,
        active_turns_truncated,
        active_turns,
    }
}

pub struct HarnessDiagnosticsOptions<'a> {
    pub db: &'a Arc<DeskDb>,
    pub data_dir: &'a std::path::Path,
    pub disk_guard: Arc<DiskGuard>,
    pub cached_af_version: Option<&'a str>,
    pub isolation_active: bool,
    pub class_b_disabled: bool,
    pub now_ms: Option<i64>,
    pub budget: TurnBudgetConfig,
}

pub async fn collect_harness_diagnostics_with_options(
    opts: HarnessDiagnosticsOptions<'_>,
) -> Result<HarnessDiagnosticsReport, af_desk_db::DbError> {
    let prov_dir = opts.data_dir.to_path_buf();
    let stor_dir = opts.data_dir.to_path_buf();
    let disk_guard = Arc::clone(&opts.disk_guard);
    let providers_fut = tokio::time::timeout(
        BLOCKING_DIAG_TIMEOUT,
        tokio::task::spawn_blocking(move || collect_provider_diagnostics(Some(&prov_dir))),
    );
    let storage_fut = tokio::time::timeout(
        BLOCKING_DIAG_TIMEOUT,
        tokio::task::spawn_blocking(move || collect_storage_diagnostic(&disk_guard, &stor_dir)),
    );
    let af_fut =
        probe_af_cli_readonly(opts.data_dir, opts.cached_af_version, opts.isolation_active);
    let (providers_res, storage_res, af_cli) = tokio::join!(providers_fut, storage_fut, af_fut);
    let providers = match providers_res {
        Ok(Ok(entries)) => entries,
        _ => Vec::new(),
    };
    let storage = match storage_res {
        Ok(Ok(diag)) => diag,
        _ => unknown_storage_diagnostic(),
    };
    let rows = if opts.class_b_disabled {
        Vec::new()
    } else {
        run_db(opts.db, load_active_turn_rows).await?
    };
    let now_ms = opts
        .now_ms
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
    let turn_budget = build_turn_budget_summary(&rows, now_ms, opts.budget, opts.class_b_disabled);
    Ok(HarnessDiagnosticsReport {
        schema: SCHEMA_ID,
        read_only: true,
        is_run_done_truth: false,
        class_b_off_env: CLASS_B_OFF_ENV,
        class_b_disabled: opts.class_b_disabled,
        unship_trigger_defined: !UNSHIP_TRIGGER.trim().is_empty(),
        providers,
        af_cli,
        storage,
        turn_budget,
    })
}

pub fn attach_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub async fn handle_http(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return attach_no_store(json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the Nara owner can read harness diagnostics.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let class_b_disabled = is_class_b_disabled();
    let budget = current_turn_budget_config();
    let cached_af_version = ctx
        .server_state
        .as_ref()
        .and_then(|state| state.af_cli_probe.cached_version());
    let isolation_active = ctx
        .server_state
        .as_ref()
        .is_some_and(|state| state.publish_credential.is_some());
    let disk_guard = match ctx.server_state.as_ref() {
        Some(state) => Arc::clone(&state.batch3_state.disk_guard),
        None => Arc::new(DiskGuard::new()),
    };
    let report = match collect_harness_diagnostics_with_options(HarnessDiagnosticsOptions {
        db: ctx.db,
        data_dir: ctx.data_dir,
        disk_guard,
        cached_af_version: cached_af_version.as_deref(),
        isolation_active,
        class_b_disabled,
        now_ms: None,
        budget,
    })
    .await
    {
        Ok(report) => report,
        Err(err) => {
            return attach_no_store(crate::routes_batch1::db_error_response(
                err,
                &ctx.as_batch1(),
            ));
        }
    };
    attach_no_store(json_response_opts(
        StatusCode::OK,
        &json!(report),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use serde_json::json;

    use super::*;

    fn test_budget(budget_ms: u64, budget_source: &'static str) -> TurnBudgetConfig {
        TurnBudgetConfig {
            budget_ms,
            inactivity_budget_ms: budget_ms.min(600_000),
            budget_source,
        }
    }

    fn sample_turn(id: &str, status: &str, started_at: &str) -> TurnRecord {
        TurnRecord {
            session_id: "s1".to_string(),
            id: id.to_string(),
            thread_id: "th1".to_string(),
            status: status.to_string(),
            started_at: started_at.to_string(),
            completed_at: None,
            error: None,
            fork_point: None,
            kind: None,
            stop_reason: None,
        }
    }

    #[test]
    fn unship_trigger_and_class_b_switch_parsing() {
        assert!(!UNSHIP_TRIGGER.trim().is_empty());
        assert!(UNSHIP_TRIGGER.contains("AFDESK_B_OFF=1"));
        assert!(UNSHIP_TRIGGER.contains("cached_version()"));
        assert!(UNSHIP_TRIGGER.contains("404"));
        assert!(is_class_b_disabled_value(Some("1")));
        assert!(is_class_b_disabled_value(Some(" 1 ")));
        assert!(!is_class_b_disabled_value(Some("0")));
        assert!(!is_class_b_disabled_value(Some("")));
        assert!(!is_class_b_disabled_value(None));
    }

    #[test]
    fn compute_turn_timing_clamps_and_flags_nearing_budget() {
        let base_ms = chrono::DateTime::parse_from_rfc3339("2026-12-27T00:00:00Z")
            .expect("parse base")
            .timestamp_millis();
        let budget = test_budget(10_000, DEFAULT_BUDGET_SOURCE);

        let below = compute_turn_timing(
            "t-below",
            "running",
            "2026-12-27T00:00:00Z",
            None,
            base_ms + 7_999,
            budget,
        )
        .expect("timing below");
        assert_eq!(below.elapsed_ms, 7_999);
        assert_eq!(below.remaining_ms, Some(2_001));
        assert_eq!(below.budget_ms, Some(10_000));
        assert_eq!(below.inactivity_budget_ms, Some(10_000));
        assert_eq!(below.started_at_source, TURN_STARTED_AT_SOURCE);
        assert!(!below.nearing_budget);
        assert!(!below.is_run_done_truth);

        let at_threshold = compute_turn_timing(
            "t-80",
            "running",
            "2026-12-27T00:00:00Z",
            None,
            base_ms + 8_000,
            test_budget(10_000, ENV_BUDGET_SOURCE),
        )
        .expect("timing 80%");
        assert_eq!(at_threshold.elapsed_ms, 8_000);
        assert_eq!(at_threshold.remaining_ms, Some(2_000));
        assert!(at_threshold.nearing_budget);
        assert_eq!(at_threshold.budget_source, ENV_BUDGET_SOURCE);
        assert!(!at_threshold.is_run_done_truth);

        let over = compute_turn_timing(
            "t-over",
            "running",
            "2026-12-27T00:00:00Z",
            None,
            base_ms + 15_000,
            budget,
        )
        .expect("timing over");
        assert_eq!(over.elapsed_ms, 15_000);
        assert_eq!(over.remaining_ms, Some(0));
        assert!(over.nearing_budget);
        assert!(!over.is_run_done_truth);

        let future = compute_turn_timing(
            "t-future",
            "running",
            "2026-12-27T00:00:00Z",
            None,
            base_ms - 5_000,
            budget,
        )
        .expect("timing future");
        assert_eq!(future.elapsed_ms, 0);
        assert_eq!(future.remaining_ms, Some(10_000));
        assert!(!future.nearing_budget);

        assert!(
            compute_turn_timing("t-bad", "running", "not-a-timestamp", None, base_ms, budget)
                .is_none()
        );
        assert!(
            compute_turn_timing(
                "t-zero",
                "running",
                "2026-12-27T00:00:00Z",
                None,
                base_ms,
                test_budget(0, DEFAULT_BUDGET_SOURCE)
            )
            .is_none()
        );
    }

    #[test]
    fn queued_turn_omits_budget_and_waited_turn_uses_agent_turn_started_timestamp() {
        let queued_at_str = "2026-12-27T00:00:00Z";
        let exec_started_str = "2026-12-27T00:55:00Z";
        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-12-27T01:00:00Z")
            .expect("parse now")
            .timestamp_millis();
        let exec_started_ms = chrono::DateTime::parse_from_rfc3339(exec_started_str)
            .expect("parse exec start")
            .timestamp_millis();
        let budget = test_budget(3_600_000, DEFAULT_BUDGET_SOURCE);

        let queued = compute_turn_timing("t-q", "queued", queued_at_str, None, now_ms, budget)
            .expect("queued timing");
        assert_eq!(queued.budget_ms, None);
        assert_eq!(queued.inactivity_budget_ms, None);
        assert_eq!(queued.remaining_ms, None);
        assert!(!queued.nearing_budget);
        assert_eq!(queued.budget_source, QUEUED_BUDGET_SOURCE);
        assert_eq!(queued.started_at_source, TURN_STARTED_AT_SOURCE);

        let queued_session =
            compute_session_turn_timing("t-q", "queued", queued_at_str, None, budget)
                .expect("queued session timing");
        assert_eq!(queued_session.budget_ms, None);
        assert_eq!(queued_session.inactivity_budget_ms, None);
        assert_eq!(queued_session.budget_source, QUEUED_BUDGET_SOURCE);

        let running = compute_turn_timing(
            "t-run",
            "running",
            queued_at_str,
            Some(exec_started_str),
            now_ms,
            budget,
        )
        .expect("running timing");
        assert_eq!(running.started_at_ms, exec_started_ms);
        assert_eq!(running.started_at_source, EXEC_STARTED_SOURCE);
        assert_eq!(running.elapsed_ms, 300_000);
        assert_eq!(running.remaining_ms, Some(3_300_000));
        assert_eq!(running.inactivity_budget_ms, Some(600_000));
        assert!(!running.nearing_budget);
        assert!(!running.is_run_done_truth);
    }

    #[test]
    fn pick_active_turn_prefers_running_over_starting_and_queued() {
        let turns = vec![
            sample_turn("t-done", "completed", "2026-12-27T00:00:00Z"),
            sample_turn("t-queued", "queued", "2026-12-27T00:00:02Z"),
            sample_turn("t-running", "running", "2026-12-27T00:00:05Z"),
            sample_turn("t-failed", "failed", "2026-12-27T00:00:08Z"),
        ];
        let picked = pick_active_turn(&turns).expect("running turn picked");
        assert_eq!(picked.id, "t-running");
    }

    #[test]
    fn extract_version_token_blocks_paths_and_secrets() {
        let (clean, trunc) = extract_version_token("af 1.2.3\nextra-line");
        assert_eq!(clean.as_deref(), Some("1.2.3"));
        assert!(!trunc);

        let (with_path, _) = extract_version_token("af 1.2.3 (/Users/example/bin/af)");
        assert_eq!(with_path.as_deref(), Some("1.2.3"));
        assert!(!with_path.as_deref().unwrap_or("").contains("/Users/"));

        let (semver_pre, _) = extract_version_token("cli v0.14.2-rc.1+build.5");
        assert_eq!(semver_pre.as_deref(), Some("v0.14.2-rc.1+build.5"));

        let (only_path, _) = extract_version_token("/Users/example/bin/af");
        assert_eq!(only_path, None);

        let (secret, _) = extract_version_token("af sk-ant-api03-1234567890abcdef1234567890abcdef");
        assert_eq!(secret, None);

        let (two_part, _) = extract_version_token("af 1.2");
        assert_eq!(two_part, None);

        let (leading_zero, _) = extract_version_token("af 01.2.3");
        assert_eq!(leading_zero, None);

        let (build_secret, _) =
            extract_version_token("1.2.3+sk-ant-api03-1234567890abcdef1234567890abcdef");
        assert_eq!(build_secret, None);

        let long = format!("af 1.2.3 {}", "x".repeat(MAX_PROBE_VERSION_BYTES + 40));
        let (capped, long_trunc) = extract_version_token(&long);
        assert!(long_trunc);
        assert_eq!(capped.as_deref(), Some("1.2.3"));
    }

    #[test]
    fn provider_diagnostics_matches_descriptor_registry() {
        let entries = collect_provider_diagnostics(None);
        let expected: Vec<&str> = SupportedProvider::ALL
            .into_iter()
            .map(|provider| provider.descriptor().id)
            .collect();
        let actual: Vec<&str> = entries.iter().map(|entry| entry.id).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn storage_pressure_classification_aligns_with_disk_guard_2_gib() {
        assert_eq!(DISK_LOW_THRESHOLD_BYTES, 2 * 1024 * 1024 * 1024);
        assert_eq!(classify_storage_pressure(None, None), "unknown");
        assert_eq!(
            classify_storage_pressure(Some(DISK_CRITICAL_THRESHOLD_BYTES - 1), Some(u64::MAX)),
            "critical"
        );
        assert_eq!(
            classify_storage_pressure(Some(DISK_LOW_THRESHOLD_BYTES - 1), Some(u64::MAX)),
            "low"
        );
        assert_eq!(
            classify_storage_pressure(
                Some(DISK_LOW_THRESHOLD_BYTES),
                Some(DISK_LOW_THRESHOLD_BYTES)
            ),
            "ok"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn af_version_probe_enforces_truncation_path_stripping_and_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-cd-g6-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("mkdir");

        let path_script = dir.join("with_path.sh");
        fs::write(
            &path_script,
            "#!/bin/sh\nprintf 'af 1.2.3 (/Users/example/bin/af)\\n'\n",
        )
        .expect("write path script");
        fs::set_permissions(&path_script, fs::Permissions::from_mode(0o755))
            .expect("chmod path script");
        let parsed = probe_af_cli_version_exec_until(
            &path_script,
            tokio::time::Instant::now() + Duration::from_secs(2),
            64,
            true,
        )
        .await;
        assert!(parsed.available);
        assert_eq!(parsed.version.as_deref(), Some("1.2.3"));
        assert!(!parsed.version.unwrap_or_default().contains("/Users/"));

        let fast_script = dir.join("fast.sh");
        fs::write(
            &fast_script,
            "#!/bin/sh\nprintf 'af 9.9.9-very-long-version-string'\n",
        )
        .expect("write fast");
        fs::set_permissions(&fast_script, fs::Permissions::from_mode(0o755)).expect("chmod fast");
        let fast = probe_af_cli_version_exec_until(
            &fast_script,
            tokio::time::Instant::now() + Duration::from_secs(2),
            10,
            true,
        )
        .await;
        assert!(!fast.available);
        assert!(fast.truncated);
        assert!(!fast.timed_out);
        assert!(fast.version.is_none());

        let slow_script = dir.join("slow.sh");
        fs::write(&slow_script, "#!/bin/sh\nsleep 5\n").expect("write slow");
        fs::set_permissions(&slow_script, fs::Permissions::from_mode(0o755)).expect("chmod slow");
        let slow = probe_af_cli_version_exec_until(
            &slow_script,
            tokio::time::Instant::now() + Duration::from_millis(80),
            64,
            true,
        )
        .await;
        assert!(!slow.available);
        assert!(slow.timed_out);
        assert!(slow.version.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn collect_diagnostics_is_readonly_and_uses_exec_start_event() {
        let dir = std::env::temp_dir().join(format!("af-cd-g6-diag-{}", uuid::Uuid::new_v4()));
        let proj_dir = dir.join("proj");
        fs::create_dir_all(&proj_dir).expect("mkdir proj");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("in-memory db"),
        );
        let provider_id = SupportedProvider::ALL[0].id();
        db.create_project(&json!({"id": "p1", "name": "P1", "path": proj_dir}))
            .expect("create project");
        db.create_session(
            &json!({
                "id": "s1",
                "projectId": "p1",
                "provider": provider_id,
                "role": "agent",
                "title": "Timing"
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("create session");
        let base_ms = chrono::DateTime::parse_from_rfc3339("2026-12-27T00:00:00Z")
            .expect("parse base")
            .timestamp_millis();
        let exec_ms = chrono::DateTime::parse_from_rfc3339("2026-12-27T00:55:00Z")
            .expect("parse exec")
            .timestamp_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-27T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 't1', 'th1', 'running', '2026-12-27T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO events (session_id, type, payload, ts) VALUES ('s1', 'agent.turn.started', ?1, '2026-12-27T00:55:00Z')",
                [json!({
                    "type": "turn.started",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "t1",
                    "turn": {
                        "id": "t1",
                        "startedAt": "2026-12-27T00:55:00Z"
                    }
                }).to_string()],
            )?;
            Ok(())
        })
        .expect("seed turn and exec start event");

        let disk_guard = Arc::new(DiskGuard::new());
        disk_guard.set_override_free_bytes(Some(2 * DISK_LOW_THRESHOLD_BYTES));
        let counts_before: (i64, i64, i64) = db
            .with_conn(|conn| {
                Ok((
                    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?,
                    conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?,
                    conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
                ))
            })
            .expect("counts before");

        let enabled = collect_harness_diagnostics_with_options(HarnessDiagnosticsOptions {
            db: &db,
            data_dir: &dir,
            disk_guard: Arc::clone(&disk_guard),
            cached_af_version: Some("af 1.0.0 (/Users/example/bin/af)"),
            isolation_active: true,
            class_b_disabled: false,
            now_ms: Some(base_ms + 3_600_000),
            budget: test_budget(3_600_000, DEFAULT_BUDGET_SOURCE),
        })
        .await
        .expect("enabled report");
        assert!(enabled.read_only);
        assert!(!enabled.is_run_done_truth);
        assert!(!enabled.class_b_disabled);
        assert_eq!(enabled.af_cli.version.as_deref(), Some("1.0.0"));
        assert!(enabled.turn_budget.turn_timing_enabled);
        assert_eq!(enabled.turn_budget.active_turn_count, 1);
        assert_eq!(enabled.turn_budget.nearing_budget_count, 0);
        assert_eq!(
            enabled.turn_budget.active_turns[0].timing.started_at_ms,
            exec_ms
        );
        assert_eq!(
            enabled.turn_budget.active_turns[0].timing.started_at_source,
            EXEC_STARTED_SOURCE
        );
        assert_eq!(
            enabled.turn_budget.active_turns[0].timing.remaining_ms,
            Some(3_300_000)
        );
        assert!(!enabled.turn_budget.active_turns[0].timing.nearing_budget);
        assert!(!enabled.turn_budget.active_turns[0].timing.is_run_done_truth);
        let serialized = serde_json::to_string(&enabled).expect("serialize");
        assert!(!serialized.contains(&dir.display().to_string()));
        assert!(!serialized.contains("/Users/example/bin/af"));

        let disabled = collect_harness_diagnostics_with_options(HarnessDiagnosticsOptions {
            db: &db,
            data_dir: &dir,
            disk_guard,
            cached_af_version: Some("af 1.0.0"),
            isolation_active: true,
            class_b_disabled: true,
            now_ms: Some(base_ms + 3_600_000),
            budget: test_budget(3_600_000, DEFAULT_BUDGET_SOURCE),
        })
        .await
        .expect("disabled report");
        assert!(disabled.class_b_disabled);
        assert!(!disabled.turn_budget.turn_timing_enabled);
        assert_eq!(disabled.turn_budget.active_turn_count, 0);
        assert!(disabled.turn_budget.active_turns.is_empty());

        let counts_after: (i64, i64, i64) = db
            .with_conn(|conn| {
                Ok((
                    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?,
                    conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?,
                    conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
                ))
            })
            .expect("counts after");
        assert_eq!(counts_before, counts_after);

        let _ = fs::remove_dir_all(&dir);
    }
}
