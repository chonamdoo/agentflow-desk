use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};
use crate::settings::normalize_provider_id;
use crate::write::{now_iso, with_write_tx};

const SAME_RESET_MS: i64 = 120_000;

#[derive(Debug, Clone)]
pub struct RecordTurnUsageInput {
    pub session_id: String,
    pub turn_id: String,
    pub thread_id: String,
    pub project_id: Option<String>,
    pub provider: String,
    pub account_id: Option<String>,
    pub model: String,
    pub role: String,
    pub source: String,
    pub automation_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: Option<f64>,
    pub ts: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RecordRateLimitWindowInput {
    pub account_id: String,
    pub provider: String,
    pub window_id: String,
    pub status: String,
    pub used_percent: Option<f64>,
    pub resets_at: Option<String>,
    pub observed_at: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SessionUsageAttribution {
    pub project_id: Option<String>,
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub role: String,
    pub source: String,
    pub automation_id: Option<String>,
}

struct StoredRateLimitWindow {
    used_percent: Option<f64>,
    used_percent_at: Option<String>,
    observed_at: String,
    resets_at: Option<String>,
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn normalize_ledger_provider(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = normalize_provider_id(&lower);
    if normalized.is_empty() {
        "unknown".to_string()
    } else {
        normalized.to_string()
    }
}

fn normalize_reported_cost(reported: Option<f64>, total_tokens: i64) -> Option<f64> {
    match reported {
        None => None,
        Some(cost) if !cost.is_finite() || cost < 0.0 => None,
        Some(cost) if cost == 0.0 && total_tokens > 0 => None,
        Some(cost) => Some(cost),
    }
}

fn parse_rfc3339_millis(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn same_reset(stored: &str, next: &str) -> bool {
    match (parse_rfc3339_millis(stored), parse_rfc3339_millis(next)) {
        (Some(a), Some(b)) => (a - b).abs() <= SAME_RESET_MS,
        _ => stored == next,
    }
}

fn load_stored_window(
    conn: &Connection,
    account_id: &str,
    window_id: &str,
) -> Result<Option<StoredRateLimitWindow>, DbError> {
    conn.query_row(
        "SELECT used_percent, used_percent_at, observed_at, resets_at
         FROM rate_limit_windows
         WHERE account_id = ?1 AND window_id = ?2
         LIMIT 1",
        params![account_id, window_id],
        |r| {
            Ok(StoredRateLimitWindow {
                used_percent: r.get(0)?,
                used_percent_at: r.get(1)?,
                observed_at: r.get(2)?,
                resets_at: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn resolve_percent_fields(
    next: Option<f64>,
    prev: Option<&StoredRateLimitWindow>,
    observed_at: &str,
) -> (Option<f64>, Option<String>) {
    if let Some(pct) = next.filter(|v| v.is_finite()) {
        return (Some(pct.clamp(0.0, 100.0)), Some(observed_at.to_string()));
    }
    let Some(prev) = prev else {
        return (None, None);
    };
    let Some(prev_pct) = prev.used_percent else {
        return (None, None);
    };
    let still_active = match (
        prev.resets_at.as_deref().and_then(parse_rfc3339_millis),
        parse_rfc3339_millis(observed_at),
    ) {
        (Some(reset_ms), Some(obs_ms)) => reset_ms > obs_ms,
        _ => false,
    };
    if !still_active {
        return (None, None);
    }
    let at = prev
        .used_percent_at
        .clone()
        .unwrap_or_else(|| prev.observed_at.clone());
    (Some(prev_pct), Some(at))
}

fn extract_started_by_kind(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        match val {
            Value::String(s) => {
                let kind = s.trim();
                if kind.is_empty() || kind.eq_ignore_ascii_case("human") {
                    return "user".to_string();
                }
                return kind.to_string();
            }
            Value::Object(obj) => {
                if let Some(kind) = obj
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if kind.eq_ignore_ascii_case("human") {
                        return "user".to_string();
                    }
                    return kind.to_string();
                }
            }
            _ => {}
        }
    }
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("human") {
        "user".to_string()
    } else {
        trimmed.to_string()
    }
}

fn source_of_session(started_by_kind: &str, autonomy_mode: Option<&str>) -> String {
    let is_factory = matches!(
        autonomy_mode.map(str::trim),
        Some("software_factory" | "dark_factory")
    );
    if started_by_kind == "user" {
        "user".to_string()
    } else if is_factory {
        "factory".to_string()
    } else {
        started_by_kind.to_string()
    }
}

struct RawSessionAttributionRow {
    project_id: Option<String>,
    provider: String,
    account_id: Option<String>,
    model: Option<String>,
    role: String,
    started_by: String,
    automation_run_id: Option<String>,
}

impl DeskDb {
    pub fn session_usage_attribution(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionUsageAttribution>, DbError> {
        self.with_conn(|conn| {
            let row: Option<RawSessionAttributionRow> = conn
                .query_row(
                    "SELECT project_id, provider, account_id, model, role, started_by, automation_run_id
                     FROM sessions WHERE id = ?1 LIMIT 1",
                    [session_id],
                    |r| {
                        Ok(RawSessionAttributionRow {
                            project_id: r.get(0)?,
                            provider: r.get(1)?,
                            account_id: r.get(2)?,
                            model: r.get(3)?,
                            role: r.get(4)?,
                            started_by: r.get(5)?,
                            automation_run_id: r.get(6)?,
                        })
                    },
                )
                .optional()?;
            let Some(RawSessionAttributionRow {
                project_id,
                provider: raw_provider,
                account_id: account_id_opt,
                model: model_opt,
                role,
                started_by: started_by_raw,
                automation_run_id,
            }) = row
            else {
                return Ok(None);
            };
            let provider = normalize_ledger_provider(&raw_provider);
            let account_id = non_empty_trimmed(account_id_opt.as_deref())
                .unwrap_or_else(|| format!("default:{provider}"));
            let model = non_empty_trimmed(model_opt.as_deref())
                .unwrap_or_else(|| "default".to_string());
            let autonomy_mode: Option<String> = if let Some(pid) = project_id.as_deref() {
                conn.query_row(
                    "SELECT autonomy_mode FROM projects WHERE id = ?1 LIMIT 1",
                    [pid],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let automation_id: Option<String> = if let Some(run_id) = automation_run_id.as_deref() {
                conn.query_row(
                    "SELECT automation_id FROM automation_runs WHERE id = ?1 LIMIT 1",
                    [run_id],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let started_by_kind = if automation_id.is_some() {
                "automation".to_string()
            } else {
                extract_started_by_kind(&started_by_raw)
            };
            let source = source_of_session(&started_by_kind, autonomy_mode.as_deref());
            Ok(Some(SessionUsageAttribution {
                project_id,
                provider,
                account_id,
                model,
                role: non_empty_trimmed(Some(&role)).unwrap_or_else(|| "agent".to_string()),
                source,
                automation_id,
            }))
        })
    }

    pub fn record_turn_usage(&self, input: RecordTurnUsageInput) -> Result<(), DbError> {
        let session_id = input.session_id.trim().to_string();
        let turn_id = input.turn_id.trim().to_string();
        let thread_id = input.thread_id.trim().to_string();
        if session_id.is_empty() || turn_id.is_empty() || thread_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_usage_record",
                message: "session_id, turn_id, and thread_id are required".to_string(),
            });
        }
        let provider = normalize_ledger_provider(&input.provider);
        let account_id = non_empty_trimmed(input.account_id.as_deref())
            .unwrap_or_else(|| format!("default:{provider}"));
        let model = non_empty_trimmed(Some(&input.model)).unwrap_or_else(|| "default".to_string());
        let role = non_empty_trimmed(Some(&input.role)).unwrap_or_else(|| "agent".to_string());
        let source = non_empty_trimmed(Some(&input.source)).unwrap_or_else(|| "user".to_string());
        let project_id = non_empty_trimmed(input.project_id.as_deref());
        let automation_id = non_empty_trimmed(input.automation_id.as_deref());
        let input_tokens = input.input_tokens.max(0);
        let output_tokens = input.output_tokens.max(0);
        let cache_read_tokens = input.cache_read_tokens.max(0);
        let cache_write_tokens = input.cache_write_tokens.max(0);
        let reasoning_tokens = input.reasoning_tokens.max(0);
        let total_tokens =
            input_tokens + output_tokens + cache_read_tokens + cache_write_tokens + reasoning_tokens;
        let reported_cost_usd = normalize_reported_cost(input.reported_cost_usd, total_tokens);
        let ts = non_empty_trimmed(input.ts.as_deref()).unwrap_or_else(now_iso);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO usage_ledger (
                        session_id, turn_id, thread_id, project_id, provider, account_id,
                        model, role, source, automation_id,
                        input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
                        reported_cost_usd, ts, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17)
                    ON CONFLICT(session_id, turn_id) DO UPDATE SET
                        thread_id = excluded.thread_id,
                        project_id = excluded.project_id,
                        provider = excluded.provider,
                        account_id = excluded.account_id,
                        model = excluded.model,
                        role = excluded.role,
                        source = excluded.source,
                        automation_id = excluded.automation_id,
                        input_tokens = excluded.input_tokens,
                        output_tokens = excluded.output_tokens,
                        cache_read_tokens = excluded.cache_read_tokens,
                        cache_write_tokens = excluded.cache_write_tokens,
                        reasoning_tokens = excluded.reasoning_tokens,
                        reported_cost_usd = excluded.reported_cost_usd,
                        updated_at = excluded.updated_at",
                    params![
                        session_id,
                        turn_id,
                        thread_id,
                        project_id,
                        provider,
                        account_id,
                        model,
                        role,
                        source,
                        automation_id,
                        input_tokens,
                        output_tokens,
                        cache_read_tokens,
                        cache_write_tokens,
                        reasoning_tokens,
                        reported_cost_usd,
                        ts,
                    ],
                )?;
                Ok(())
            })
        })
    }

    pub fn upsert_rate_limit_window(
        &self,
        input: RecordRateLimitWindowInput,
    ) -> Result<(), DbError> {
        let provider = normalize_ledger_provider(&input.provider);
        let account_id = non_empty_trimmed(Some(&input.account_id))
            .unwrap_or_else(|| format!("default:{provider}"));
        let window_id = non_empty_trimmed(Some(&input.window_id))
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_rate_limit_window",
                message: "window_id is required".to_string(),
            })?;
        let status = non_empty_trimmed(Some(&input.status)).unwrap_or_else(|| "ok".to_string());
        let observed_at =
            non_empty_trimmed(input.observed_at.as_deref()).unwrap_or_else(now_iso);
        let next_resets_at = non_empty_trimmed(input.resets_at.as_deref());
        let session_id = non_empty_trimmed(input.session_id.as_deref());

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let prev = load_stored_window(tx, &account_id, &window_id)?;
                let (used_percent, used_percent_at) =
                    resolve_percent_fields(input.used_percent, prev.as_ref(), &observed_at);
                let resets_at = match (
                    prev.as_ref().and_then(|p| p.resets_at.as_deref()),
                    next_resets_at.as_deref(),
                ) {
                    (Some(stored), Some(next)) if same_reset(stored, next) => {
                        Some(stored.to_string())
                    }
                    _ => next_resets_at,
                };
                tx.execute(
                    "INSERT INTO rate_limit_windows (
                        account_id, provider, window_id, status, used_percent, used_percent_at,
                        resets_at, observed_at, session_id
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    ON CONFLICT(account_id, window_id) DO UPDATE SET
                        provider = excluded.provider,
                        status = excluded.status,
                        used_percent = excluded.used_percent,
                        used_percent_at = excluded.used_percent_at,
                        resets_at = excluded.resets_at,
                        observed_at = excluded.observed_at,
                        session_id = COALESCE(excluded.session_id, rate_limit_windows.session_id)",
                    params![
                        account_id,
                        provider,
                        window_id,
                        status,
                        used_percent,
                        used_percent_at,
                        resets_at,
                        observed_at,
                        session_id,
                    ],
                )?;
                Ok(())
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
    }

    #[test]
    fn record_turn_usage_upserts_and_estimates_unreported_cost() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-est".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 1_000,
            output_tokens: 500,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: Some(0.0),
            ts: Some("2026-11-30T01:00:00Z".to_string()),
        })
        .expect("insert turn usage");

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-est".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 2_000,
            output_tokens: 1_000,
            cache_read_tokens: 1_000,
            cache_write_tokens: 0,
            reasoning_tokens: 100,
            reported_cost_usd: Some(0.0),
            ts: Some("2026-11-30T02:00:00Z".to_string()),
        })
        .expect("upsert turn usage");

        let report = db
            .usage_report("2026-11-30", "2026-11-30", None)
            .expect("report");
        assert_eq!(report.totals.turns, 1);
        assert_eq!(report.totals.input_tokens, 2_000);
        assert_eq!(report.totals.output_tokens, 1_000);
        assert!((report.totals.cost_usd - 0.02025).abs() < 1e-9);

        let sess = db.usage_session("s-est").expect("session usage");
        assert_eq!(sess.turns, 1);
        assert!((sess.totals.cost_usd - 0.02025).abs() < 1e-9);
    }

    #[test]
    fn upsert_rate_limit_window_preserves_percent_while_reset_is_future() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "warning".to_string(),
            used_percent: Some(67.5),
            resets_at: Some("2026-11-30T18:00:00Z".to_string()),
            observed_at: Some("2026-11-30T15:00:00Z".to_string()),
            session_id: Some("s1".to_string()),
        })
        .expect("initial window");

        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "limited".to_string(),
            used_percent: None,
            resets_at: Some("2026-11-30T18:01:00Z".to_string()),
            observed_at: Some("2026-11-30T16:00:00Z".to_string()),
            session_id: Some("s1".to_string()),
        })
        .expect("status-only window");

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].status, "limited");
        assert_eq!(limits.windows[0].used_percent, Some(67.5));
        assert_eq!(
            limits.windows[0].used_percent_at.as_deref(),
            Some("2026-11-30T15:00:00Z")
        );
        assert_eq!(
            limits.windows[0].resets_at.as_deref(),
            Some("2026-11-30T18:00:00Z")
        );

        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "ok".to_string(),
            used_percent: None,
            resets_at: Some("2026-11-30T23:00:00Z".to_string()),
            observed_at: Some("2026-11-30T18:05:00Z".to_string()),
            session_id: Some("s1".to_string()),
        })
        .expect("expired window cleared");

        let limits_after = db.usage_limits().expect("limits after reset");
        assert_eq!(limits_after.windows[0].status, "ok");
        assert_eq!(limits_after.windows[0].used_percent, None);
    }
}
