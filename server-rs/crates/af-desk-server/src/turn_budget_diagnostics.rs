use std::process::Stdio;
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

use crate::disk_guard::DiskGuard;
use crate::providers::SupportedProvider;
use crate::routes_batch1::run_db;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-server/src/turn_budget_diagnostics.rs, its export in lib.rs, its call sites in features/read_api/sessions.rs and routes_batch2/mod.rs, the /api/diagnostics/harness entries in auth.rs and mobile_project_scope.rs, and the CD-G6 contract notes once provider CLIs natively expose bounded turn elapsed/remaining timing and read-only harness environment health or quarterly ADR-0023 §2.5/§2.6 audits confirm zero operator reliance. Behavior after removal must equal AFDESK_B_OFF=1: session read payloads omit turnTiming and GET /api/diagnostics/harness reports classBDisabled=true without mutating DB, af ledger, or run.done.";
pub const SCHEMA_ID: &str = "afdesk.harness-diagnostics.v1";
pub const NEARING_BUDGET_NUMERATOR: u64 = 4;
pub const NEARING_BUDGET_DENOMINATOR: u64 = 5;
pub const NEARING_BUDGET_THRESHOLD_PCT: u64 = 80;
pub const DISK_LOW_THRESHOLD_BYTES: u64 = 1024 * 1024 * 1024;
pub const DISK_CRITICAL_THRESHOLD_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_BUDGET_SOURCE: &str = "default_turn_timeout";
const ENV_BUDGET_SOURCE: &str = "env:AFDESK_TURN_TIMEOUT_SECS";
const AF_VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PROBE_VERSION_BYTES: usize = 256;
const MAX_ACTIVE_TURN_SUMMARIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnTiming {
    pub turn_id: String,
    pub started_at_ms: i64,
    pub elapsed_ms: u64,
    pub budget_ms: u64,
    pub remaining_ms: u64,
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
}

pub fn is_class_b_disabled_value(raw: Option<&str>) -> bool {
    matches!(raw.map(str::trim), Some("1"))
}

pub fn is_class_b_disabled() -> bool {
    is_class_b_disabled_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

pub fn current_turn_budget() -> (u64, &'static str) {
    let has_env_override = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .is_some_and(|secs| secs > 0);
    let budget_ms = u64::try_from(crate::cli_turn_types::turn_timeout_duration().as_millis())
        .unwrap_or(u64::MAX);
    let source = if has_env_override {
        ENV_BUDGET_SOURCE
    } else {
        DEFAULT_BUDGET_SOURCE
    };
    (budget_ms, source)
}

pub fn compute_turn_timing(
    turn_id: &str,
    started_at_raw: &str,
    now_ms: i64,
    budget_ms: u64,
    budget_source: &'static str,
) -> Option<TurnTiming> {
    if budget_ms == 0 {
        return None;
    }
    let started_at_ms = chrono::DateTime::parse_from_rfc3339(started_at_raw.trim())
        .ok()?
        .timestamp_millis();
    let elapsed_ms = u64::try_from(now_ms.saturating_sub(started_at_ms)).unwrap_or(0);
    let remaining_ms = budget_ms.saturating_sub(elapsed_ms);
    let nearing_budget = u128::from(elapsed_ms)
        .saturating_mul(u128::from(NEARING_BUDGET_DENOMINATOR))
        >= u128::from(budget_ms).saturating_mul(u128::from(NEARING_BUDGET_NUMERATOR));
    Some(TurnTiming {
        turn_id: turn_id.to_string(),
        started_at_ms,
        elapsed_ms,
        budget_ms,
        remaining_ms,
        budget_source,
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

pub fn compute_active_turn_timing(
    turns: &[TurnRecord],
    now_ms: i64,
    budget_ms: u64,
    budget_source: &'static str,
    class_b_disabled: bool,
) -> Option<TurnTiming> {
    if class_b_disabled {
        return None;
    }
    let chosen = turns
        .iter()
        .enumerate()
        .filter_map(|(idx, turn)| active_turn_priority(&turn.status).map(|prio| (prio, idx, turn)))
        .min_by_key(|(prio, idx, _)| (*prio, std::cmp::Reverse(*idx)))
        .map(|(_, _, turn)| turn)?;
    compute_turn_timing(
        &chosen.id,
        &chosen.started_at,
        now_ms,
        budget_ms,
        budget_source,
    )
}

pub fn compute_active_turn_timing_now(turns: &[TurnRecord]) -> Option<TurnTiming> {
    let class_b_disabled = is_class_b_disabled();
    if class_b_disabled {
        return None;
    }
    let (budget_ms, budget_source) = current_turn_budget();
    let now_ms = chrono::Utc::now().timestamp_millis();
    compute_active_turn_timing(turns, now_ms, budget_ms, budget_source, false)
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

fn sanitize_version_output(raw: &str) -> (Option<String>, bool) {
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
    let redacted = af_redact::redact_sensitive_text(slice);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        (None, truncated)
    } else {
        (Some(trimmed.to_string()), truncated)
    }
}

async fn probe_af_cli_version_exec(
    exe_path: &std::path::Path,
    timeout: Duration,
    max_bytes: usize,
    isolation_active: bool,
) -> AfCliDiagnostic {
    let mut cmd = Command::new(exe_path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    crate::publish_credential::strip_publish_credential_env_with_isolation(
        &mut cmd,
        isolation_active,
    );
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => {
            return AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: false,
                truncated: false,
            };
        }
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill().await;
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
        let read_res = stdout.take(limit).read_to_end(&mut buf).await;
        let status = child.wait().await;
        (read_res, status, buf)
    };
    match tokio::time::timeout(timeout, read_fut).await {
        Err(_) => {
            let _ = child.kill().await;
            AfCliDiagnostic {
                available: false,
                version: None,
                source: "unavailable",
                timed_out: true,
                truncated: false,
            }
        }
        Ok((Ok(_), Ok(status), buf)) if status.success() => {
            let byte_truncated = buf.len() > max_bytes;
            let capped = if byte_truncated {
                &buf[..max_bytes]
            } else {
                &buf[..]
            };
            let text = String::from_utf8_lossy(capped);
            let (version, line_truncated) = sanitize_version_output(&text);
            AfCliDiagnostic {
                available: true,
                version,
                source: "version_probe",
                timed_out: false,
                truncated: byte_truncated || line_truncated,
            }
        }
        Ok(_) => AfCliDiagnostic {
            available: false,
            version: None,
            source: "unavailable",
            timed_out: false,
            truncated: false,
        },
    }
}

pub async fn probe_af_cli_readonly(
    data_dir: &std::path::Path,
    cached_version: Option<&str>,
    isolation_active: bool,
) -> AfCliDiagnostic {
    if let Some(raw_ver) = cached_version {
        let (version, truncated) = sanitize_version_output(raw_ver);
        return AfCliDiagnostic {
            available: true,
            version,
            source: "cached_probe",
            timed_out: false,
            truncated,
        };
    }
    let Ok((exe_path, _state_root)) = af_desk_routes::af_exec::resolve_af_launch_for_probe(
        data_dir,
        data_dir,
        None,
        isolation_active,
    )
    .await
    else {
        return AfCliDiagnostic {
            available: false,
            version: None,
            source: "unavailable",
            timed_out: false,
            truncated: false,
        };
    };
    probe_af_cli_version_exec(
        &exe_path,
        AF_VERSION_PROBE_TIMEOUT,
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

fn load_active_turn_rows(db: &DeskDb) -> Result<Vec<ActiveTurnRow>, af_desk_db::DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT session_id, id, status, started_at \
             FROM turns \
             WHERE status IN ('running', 'starting', 'queued') \
             ORDER BY started_at ASC, rowid ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ActiveTurnRow {
                    session_id: row.get(0)?,
                    turn_id: row.get(1)?,
                    status: row.get(2)?,
                    started_at: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

fn build_turn_budget_summary(
    rows: &[ActiveTurnRow],
    now_ms: i64,
    budget_ms: u64,
    budget_source: &'static str,
    class_b_disabled: bool,
) -> TurnBudgetSummary {
    if class_b_disabled {
        return TurnBudgetSummary {
            turn_timing_enabled: false,
            budget_ms,
            budget_source,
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
            &row.started_at,
            now_ms,
            budget_ms,
            budget_source,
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
        budget_ms,
        budget_source,
        nearing_budget_threshold_pct: NEARING_BUDGET_THRESHOLD_PCT,
        active_turn_count,
        nearing_budget_count,
        active_turns_truncated,
        active_turns,
    }
}

pub struct HarnessDiagnosticsOptions<'a> {
    pub db: &'a std::sync::Arc<DeskDb>,
    pub data_dir: &'a std::path::Path,
    pub disk_guard: &'a DiskGuard,
    pub cached_af_version: Option<&'a str>,
    pub isolation_active: bool,
    pub class_b_disabled: bool,
    pub now_ms: i64,
    pub budget_ms: u64,
    pub budget_source: &'static str,
}

pub async fn collect_harness_diagnostics_with_options(
    opts: HarnessDiagnosticsOptions<'_>,
) -> Result<HarnessDiagnosticsReport, af_desk_db::DbError> {
    let providers = collect_provider_diagnostics(Some(opts.data_dir));
    let af_cli =
        probe_af_cli_readonly(opts.data_dir, opts.cached_af_version, opts.isolation_active).await;
    let storage = collect_storage_diagnostic(opts.disk_guard, opts.data_dir);
    let rows = if opts.class_b_disabled {
        Vec::new()
    } else {
        run_db(opts.db, load_active_turn_rows).await?
    };
    let turn_budget = build_turn_budget_summary(
        &rows,
        opts.now_ms,
        opts.budget_ms,
        opts.budget_source,
        opts.class_b_disabled,
    );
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
    let (budget_ms, budget_source) = current_turn_budget();
    let cached_af_version = ctx
        .server_state
        .as_ref()
        .and_then(|state| state.af_cli_probe.cached_version());
    let isolation_active = ctx
        .server_state
        .as_ref()
        .is_some_and(|state| state.publish_credential.is_some());
    let fallback_guard;
    let disk_guard = match ctx.server_state.as_ref() {
        Some(state) => state.batch3_state.disk_guard.as_ref(),
        None => {
            fallback_guard = DiskGuard::new();
            &fallback_guard
        }
    };
    let report = match collect_harness_diagnostics_with_options(HarnessDiagnosticsOptions {
        db: ctx.db,
        data_dir: ctx.data_dir,
        disk_guard,
        cached_af_version: cached_af_version.as_deref(),
        isolation_active,
        class_b_disabled,
        now_ms: chrono::Utc::now().timestamp_millis(),
        budget_ms,
        budget_source,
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
        let budget_ms = 10_000;

        let below = compute_turn_timing(
            "t-below",
            "2026-12-27T00:00:00Z",
            base_ms + 7_999,
            budget_ms,
            DEFAULT_BUDGET_SOURCE,
        )
        .expect("timing below");
        assert_eq!(below.elapsed_ms, 7_999);
        assert_eq!(below.remaining_ms, 2_001);
        assert!(!below.nearing_budget);
        assert!(!below.is_run_done_truth);

        let at_threshold = compute_turn_timing(
            "t-80",
            "2026-12-27T00:00:00Z",
            base_ms + 8_000,
            budget_ms,
            ENV_BUDGET_SOURCE,
        )
        .expect("timing 80%");
        assert_eq!(at_threshold.elapsed_ms, 8_000);
        assert_eq!(at_threshold.remaining_ms, 2_000);
        assert!(at_threshold.nearing_budget);
        assert_eq!(at_threshold.budget_source, ENV_BUDGET_SOURCE);
        assert!(!at_threshold.is_run_done_truth);

        let over = compute_turn_timing(
            "t-over",
            "2026-12-27T00:00:00Z",
            base_ms + 15_000,
            budget_ms,
            DEFAULT_BUDGET_SOURCE,
        )
        .expect("timing over");
        assert_eq!(over.elapsed_ms, 15_000);
        assert_eq!(over.remaining_ms, 0);
        assert!(over.nearing_budget);
        assert!(!over.is_run_done_truth);

        let future = compute_turn_timing(
            "t-future",
            "2026-12-27T00:00:00Z",
            base_ms - 5_000,
            budget_ms,
            DEFAULT_BUDGET_SOURCE,
        )
        .expect("timing future");
        assert_eq!(future.elapsed_ms, 0);
        assert_eq!(future.remaining_ms, budget_ms);
        assert!(!future.nearing_budget);

        assert!(
            compute_turn_timing(
                "t-bad",
                "not-a-timestamp",
                base_ms,
                budget_ms,
                DEFAULT_BUDGET_SOURCE
            )
            .is_none()
        );
        assert!(
            compute_turn_timing(
                "t-zero",
                "2026-12-27T00:00:00Z",
                base_ms,
                0,
                DEFAULT_BUDGET_SOURCE
            )
            .is_none()
        );
    }

    #[test]
    fn compute_active_turn_timing_respects_kill_switch_and_status_priority() {
        let base_ms = chrono::DateTime::parse_from_rfc3339("2026-12-27T00:00:10Z")
            .expect("parse base")
            .timestamp_millis();
        let turns = vec![
            sample_turn("t-done", "completed", "2026-12-27T00:00:00Z"),
            sample_turn("t-queued", "queued", "2026-12-27T00:00:02Z"),
            sample_turn("t-running", "running", "2026-12-27T00:00:05Z"),
            sample_turn("t-failed", "failed", "2026-12-27T00:00:08Z"),
        ];

        assert!(
            compute_active_turn_timing(&turns, base_ms, 60_000, DEFAULT_BUDGET_SOURCE, true)
                .is_none()
        );
        let picked =
            compute_active_turn_timing(&turns, base_ms, 60_000, DEFAULT_BUDGET_SOURCE, false)
                .expect("running turn picked");
        assert_eq!(picked.turn_id, "t-running");
        assert_eq!(picked.elapsed_ms, 5_000);
        assert_eq!(picked.remaining_ms, 55_000);
        assert!(!picked.is_run_done_truth);
    }

    #[test]
    fn sanitize_version_output_caps_and_redacts_secrets() {
        let (clean, trunc) = sanitize_version_output("af 1.2.3\nextra-line");
        assert_eq!(clean.as_deref(), Some("af 1.2.3"));
        assert!(!trunc);

        let long = format!("af {}", "x".repeat(MAX_PROBE_VERSION_BYTES + 40));
        let (capped, long_trunc) = sanitize_version_output(&long);
        assert!(long_trunc);
        assert!(capped.expect("capped").len() <= MAX_PROBE_VERSION_BYTES);

        let fake_token = format!("af {}", "sk-ant-api03-1234567890abcdef1234567890abcdef");
        let (redacted, _) = sanitize_version_output(&fake_token);
        let text = redacted.expect("redacted text");
        assert!(!text.contains("sk-ant-api03-1234567890abcdef1234567890abcdef"));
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
    fn storage_pressure_classification_handles_thresholds() {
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
    async fn af_version_probe_enforces_truncation_and_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-cd-g6-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("mkdir");

        let fast_script = dir.join("fast.sh");
        fs::write(
            &fast_script,
            "#!/bin/sh\nprintf 'af 9.9.9-very-long-version-string'\n",
        )
        .expect("write fast");
        fs::set_permissions(&fast_script, fs::Permissions::from_mode(0o755)).expect("chmod fast");
        let fast = probe_af_cli_version_exec(&fast_script, Duration::from_secs(2), 10, true).await;
        assert!(fast.available);
        assert!(fast.truncated);
        assert!(!fast.timed_out);
        assert_eq!(fast.version.as_deref(), Some("af 9.9.9-v"));

        let slow_script = dir.join("slow.sh");
        fs::write(&slow_script, "#!/bin/sh\nsleep 5\n").expect("write slow");
        fs::set_permissions(&slow_script, fs::Permissions::from_mode(0o755)).expect("chmod slow");
        let slow =
            probe_af_cli_version_exec(&slow_script, Duration::from_millis(80), 64, true).await;
        assert!(!slow.available);
        assert!(slow.timed_out);
        assert!(slow.version.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn collect_diagnostics_is_readonly_and_respects_class_b_off() {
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
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-27T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 't1', 'th1', 'running', '2026-12-27T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed turn");

        let disk_guard = DiskGuard::new();
        disk_guard.set_override_free_bytes(Some(2 * DISK_LOW_THRESHOLD_BYTES));
        let counts_before: (i64, i64, i64) = db
            .with_conn(|conn| {
                let sessions: i64 =
                    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
                let turns: i64 = conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?;
                let events: i64 =
                    conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
                Ok((sessions, turns, events))
            })
            .expect("counts before");

        let enabled = collect_harness_diagnostics_with_options(HarnessDiagnosticsOptions {
            db: &db,
            data_dir: &dir,
            disk_guard: &disk_guard,
            cached_af_version: Some("af 1.0.0"),
            isolation_active: true,
            class_b_disabled: false,
            now_ms: base_ms + 8_500,
            budget_ms: 10_000,
            budget_source: DEFAULT_BUDGET_SOURCE,
        })
        .await
        .expect("enabled report");
        assert!(enabled.read_only);
        assert!(!enabled.is_run_done_truth);
        assert!(!enabled.class_b_disabled);
        assert!(enabled.turn_budget.turn_timing_enabled);
        assert_eq!(enabled.turn_budget.active_turn_count, 1);
        assert_eq!(enabled.turn_budget.nearing_budget_count, 1);
        assert_eq!(
            enabled.turn_budget.active_turns[0].timing.remaining_ms,
            1_500
        );
        assert!(!enabled.turn_budget.active_turns[0].timing.is_run_done_truth);
        let serialized = serde_json::to_string(&enabled).expect("serialize");
        assert!(!serialized.contains(&dir.display().to_string()));

        let disabled = collect_harness_diagnostics_with_options(HarnessDiagnosticsOptions {
            db: &db,
            data_dir: &dir,
            disk_guard: &disk_guard,
            cached_af_version: Some("af 1.0.0"),
            isolation_active: true,
            class_b_disabled: true,
            now_ms: base_ms + 8_500,
            budget_ms: 10_000,
            budget_source: DEFAULT_BUDGET_SOURCE,
        })
        .await
        .expect("disabled report");
        assert!(disabled.class_b_disabled);
        assert!(!disabled.turn_budget.turn_timing_enabled);
        assert_eq!(disabled.turn_budget.active_turn_count, 0);
        assert!(disabled.turn_budget.active_turns.is_empty());

        let counts_after: (i64, i64, i64) = db
            .with_conn(|conn| {
                let sessions: i64 =
                    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
                let turns: i64 = conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?;
                let events: i64 =
                    conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
                Ok((sessions, turns, events))
            })
            .expect("counts after");
        assert_eq!(counts_before, counts_after);

        let _ = fs::remove_dir_all(&dir);
    }
}
