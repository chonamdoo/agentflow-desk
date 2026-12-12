use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::write::{
    append_event_on_conn, get_qa_attempt_on_conn, is_valid_sha256_hex, new_uuid,
    normalize_qa_verdict, now_iso, sha256_lower_hex, validate_qa_attempt_number,
    validate_qa_platform, with_write_tx,
};

pub const DEFAULT_QA_LEASE_TTL_MS: i64 = 60_000;
pub const QA_NODE_ONLINE_WINDOW_SECS: i64 = 120;

pub const CANONICAL_QA_REASON_CODES: [&str; 8] = [
    "device_unavailable",
    "build_failed",
    "install_failed",
    "binding_mismatch",
    "required_missing",
    "no_report",
    "interrupted",
    "infra_error",
];

static MONO_ORIGIN: OnceLock<Instant> = OnceLock::new();

pub fn now_mono_ms() -> i64 {
    let elapsed = MONO_ORIGIN.get_or_init(Instant::now).elapsed().as_millis();
    i64::try_from(elapsed).unwrap_or(i64::MAX)
}

pub fn normalize_qa_reason_code(raw: &str) -> Result<&'static str, DbError> {
    let trimmed = raw.trim();
    for code in CANONICAL_QA_REASON_CODES {
        if code.eq_ignore_ascii_case(trimmed) {
            return Ok(code);
        }
    }
    Err(DbError::InvalidInput {
        code: "invalid_reason_code",
        message: format!("Invalid QA reasonCode: {raw}"),
    })
}

fn extract_expected_artifact_for_platform(
    expected_artifacts_json: &str,
    platform: &str,
) -> Option<String> {
    let map: BTreeMap<String, String> = serde_json::from_str(expected_artifacts_json).ok()?;
    map.get(platform)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

fn catalog_required_tests(suite_id: &str, version: &str, platform: &str) -> &'static [&'static str] {
    match (suite_id, version, platform) {
        ("p0-smoke", "1" | "v1" | "v4", "android" | "ios") => &["agentflow-launch-smoke"],
        ("smoke", "1", "android" | "ios") | ("af-mobile-smoke", "v4", "android" | "ios") => {
            &["smoke.launch"]
        }
        ("smoke", "v1", "android" | "ios") => &["smoke.login"],
        ("af-mobile-smoke", "1", "android" | "ios") => &["smoke.launch", "smoke.sync"],
        _ => &[],
    }
}

struct ClaimedJobFields<'a> {
    req_id: &'a str,
    plat: &'a str,
    att: i64,
    lease_id: &'a str,
    node_id: &'a str,
    proj_id: &'a str,
    af_run: &'a str,
    commit_sha: &'a str,
    suite_id: &'a str,
    suite_ver: &'a str,
    expected_artifacts_json: &'a str,
    ttl_ms: i64,
}

fn build_claimed_job_json(fields: ClaimedJobFields<'_>) -> Value {
    let mut job = json!({
        "requestId": fields.req_id,
        "platform": fields.plat,
        "attempt": fields.att,
        "leaseId": fields.lease_id,
        "nodeId": fields.node_id,
        "projectId": fields.proj_id,
        "afRun": fields.af_run,
        "commitSha": fields.commit_sha,
        "suiteId": fields.suite_id,
        "suiteVersion": fields.suite_ver,
        "requiredTestIds": catalog_required_tests(fields.suite_id, fields.suite_ver, fields.plat),
        "leaseExpiresInMs": fields.ttl_ms,
    });
    if let (Some(expected), Some(map)) = (
        extract_expected_artifact_for_platform(fields.expected_artifacts_json, fields.plat),
        job.as_object_mut(),
    ) {
        map.insert("expectedArtifactSha256".to_string(), json!(expected));
    }
    json!({ "job": job })
}

fn parse_string_vec(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default()
}

fn normalize_platforms_from_value(
    val: Option<&Value>,
    default_all: bool,
) -> Result<Vec<String>, DbError> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Ok(if default_all {
            vec!["android".to_string(), "ios".to_string()]
        } else {
            Vec::new()
        });
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in arr {
        let Some(p) = item.as_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Platform must be android or ios".to_string(),
            });
        };
        validate_qa_platform(p)?;
        if seen.insert(p.to_string()) {
            out.push(p.to_string());
        }
    }
    out.sort();
    Ok(out)
}

fn normalize_string_list_from_value(val: Option<&Value>) -> Vec<String> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
            && seen.insert(s.to_string())
        {
            out.push(s.to_string());
        }
    }
    out
}

fn normalize_simulators_from_value(val: Option<&Value>) -> Vec<Value> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let udid_or_avd = obj
            .get("udidOrAvd")
            .or_else(|| obj.get("udid"))
            .or_else(|| obj.get("avd"))
            .or_else(|| obj.get("deviceId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_string();
        let name = obj
            .get("name")
            .or_else(|| obj.get("deviceName"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(if udid_or_avd.is_empty() {
                "Simulator"
            } else {
                udid_or_avd.as_str()
            })
            .to_string();
        let platform = obj
            .get("platform")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ios".to_string());
        let state = obj
            .get("state")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string();
        let dedup_key = format!("{platform}:{udid_or_avd}:{name}");
        if seen.insert(dedup_key) {
            out.push(json!({
                "name": name,
                "platform": platform,
                "udidOrAvd": udid_or_avd,
                "state": state,
            }));
        }
    }
    out
}

fn parse_simulators_vec(raw: Option<&str>) -> Vec<Value> {
    raw.and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
        .unwrap_or_default()
}

fn is_node_online(
    state: &str,
    last_seen_at: Option<&str>,
    last_seen_mono_ms: Option<i64>,
    current_mono_ms: i64,
) -> bool {
    if state != "active" {
        return false;
    }
    if let Some(mono) = last_seen_mono_ms
        && mono <= current_mono_ms
    {
        return (current_mono_ms - mono) <= QA_NODE_ONLINE_WINDOW_SECS * 1000;
    }
    if let Some(ts) = last_seen_at
        && let Ok(parsed) = DateTime::parse_from_rfc3339(ts)
    {
        let age_secs = (Utc::now() - parsed.with_timezone(&Utc)).num_seconds();
        return age_secs <= QA_NODE_ONLINE_WINDOW_SECS;
    }
    false
}

fn row_to_qa_node_json(r: &rusqlite::Row<'_>, current_mono_ms: i64) -> rusqlite::Result<Value> {
    let node_id: String = r.get(0)?;
    let session_id: String = r.get(1)?;
    let label: String = r.get(2)?;
    let platforms_raw: String = r.get(3)?;
    let project_ids_raw: String = r.get(4)?;
    let state: String = r.get(5)?;
    let last_seen_at: Option<String> = r.get(6)?;
    let last_seen_mono_ms: Option<i64> = r.get(7)?;
    let created_at: String = r.get(8)?;
    let updated_at: String = r.get(9)?;
    let simulators_raw: Option<String> = r.get(10)?;
    let online = is_node_online(
        &state,
        last_seen_at.as_deref(),
        last_seen_mono_ms,
        current_mono_ms,
    );
    Ok(json!({
        "nodeId": node_id,
        "sessionId": session_id,
        "label": label,
        "platforms": parse_string_vec(Some(&platforms_raw)),
        "projectIds": parse_string_vec(Some(&project_ids_raw)),
        "simulators": parse_simulators_vec(simulators_raw.as_deref()),
        "state": state,
        "online": online,
        "lastSeenAt": last_seen_at,
        "createdAt": created_at,
        "updatedAt": updated_at,
    }))
}

pub(crate) fn is_any_qa_node_online_for_request(
    conn: &Connection,
    project_id: &str,
    required_platforms: &[String],
) -> Result<bool, DbError> {
    let current_mono = now_mono_ms();
    let mut stmt = conn.prepare(
        "SELECT state, platforms_json, project_ids_json, last_seen_at, last_seen_mono_ms
         FROM qa_nodes WHERE state = 'active'",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
        ))
    })?;
    for row in rows {
        let (state, plats_raw, proj_raw, last_seen_at, last_seen_mono_ms) = row?;
        if !is_node_online(
            &state,
            last_seen_at.as_deref(),
            last_seen_mono_ms,
            current_mono,
        ) {
            continue;
        }
        let node_plats = parse_string_vec(Some(&plats_raw));
        let plat_ok = required_platforms.is_empty()
            || required_platforms
                .iter()
                .any(|p| node_plats.is_empty() || node_plats.iter().any(|np| np == p));
        if !plat_ok {
            continue;
        }
        let node_projects = parse_string_vec(Some(&proj_raw));
        let proj_ok = node_projects.is_empty() || node_projects.iter().any(|p| p == project_id);
        if proj_ok {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn rearm_qa_leases_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let nodes_exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'qa_nodes' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if nodes_exists.is_some() {
        conn.execute("UPDATE qa_nodes SET last_seen_mono_ms = NULL", [])?;
    }
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'qa_attempts' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Ok(0);
    }
    let deadline = now_mono_ms().saturating_add(DEFAULT_QA_LEASE_TTL_MS);
    let updated = conn.execute(
        "UPDATE qa_attempts SET lease_expires_mono_ms = ?1
         WHERE state IN ('leased', 'running') AND lease_id IS NOT NULL",
        params![deadline],
    )?;
    conn.execute(
        "UPDATE qa_job_leases SET expires_mono_ms = ?1 WHERE state = 'active'",
        params![deadline],
    )?;
    Ok(updated)
}

pub(crate) fn sweep_expired_qa_leases_on_conn(
    conn: &Connection,
    current_mono_ms: i64,
) -> Result<(usize, usize), DbError> {
    let now = now_iso();
    with_write_tx(conn, |tx| {
        let mut stmt = tx.prepare(
            "SELECT a.request_id, a.platform, a.attempt, a.state, a.lease_id, a.stop_requested_at,
                    r.project_id, r.af_run, r.card_key
             FROM qa_attempts a
             JOIN qa_requests r ON r.request_id = a.request_id
             WHERE a.state IN ('leased', 'running')
               AND a.lease_expires_mono_ms IS NOT NULL
               AND a.lease_expires_mono_ms <= ?1",
        )?;
        let rows = stmt
            .query_map(params![current_mono_ms], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut expired_pre_start = 0usize;
        let mut expired_running = 0usize;
        for (req_id, plat, att, state, lease_id, stop_req, project_id, af_run, card_key) in rows {
            if let Some(lid) = lease_id.as_deref() {
                tx.execute(
                    "UPDATE qa_job_leases
                     SET state = 'expired', released_at = COALESCE(released_at, ?1)
                     WHERE lease_id = ?2 AND state = 'active'",
                    params![now, lid],
                )?;
            }
            if state == "leased" {
                let next_state = if stop_req.is_some() {
                    "cancelled"
                } else {
                    "queued"
                };
                let changed = tx.execute(
                    "UPDATE qa_attempts
                     SET state = ?1,
                         lease_id = NULL,
                         leased_by_node_id = NULL,
                         lease_granted_at = NULL,
                         lease_expires_mono_ms = NULL,
                         updated_at = ?2
                     WHERE request_id = ?3 AND platform = ?4 AND attempt = ?5 AND state = 'leased'",
                    params![next_state, now, req_id, plat, att],
                )?;
                if changed == 1 {
                    expired_pre_start += 1;
                }
            } else if state == "running" {
                let changed = tx.execute(
                    "UPDATE qa_attempts
                     SET state = 'unknown',
                         verdict = 'unknown',
                         code = 'lease_expired',
                         reason_code = 'interrupted',
                         lease_expires_mono_ms = NULL,
                         updated_at = ?1
                     WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4 AND state = 'running'",
                    params![now, req_id, plat, att],
                )?;
                if changed == 1 {
                    expired_running += 1;
                    append_event_on_conn(
                        tx,
                        None,
                        "qa.result",
                        &json!({
                            "requestId": req_id,
                            "projectId": project_id,
                            "afRun": af_run,
                            "cardKey": card_key,
                            "platform": plat,
                            "attempt": att,
                            "status": "unknown",
                            "code": "lease_expired",
                            "reasonCode": "interrupted",
                            "failedStep": Value::Null,
                            "isAfRunDone": false,
                        }),
                    )?;
                }
            }
        }
        Ok((expired_pre_start, expired_running))
    })
}

fn resolve_ttl_ms(input: &Value) -> i64 {
    input
        .get("leaseTtlMs")
        .or_else(|| input.get("ttlMs"))
        .and_then(Value::as_i64)
        .filter(|&v| (1..=300_000).contains(&v))
        .unwrap_or(DEFAULT_QA_LEASE_TTL_MS)
}

fn resolve_active_node_on_conn(
    conn: &Connection,
    node_id: Option<&str>,
    session_id: Option<&str>,
) -> Result<(String, Vec<String>, Vec<String>), DbError> {
    let row: Option<(String, String, String, String, String)> = match (node_id, session_id) {
        (Some(nid), Some(sid)) => {
            let by_sess: Option<(String, String, String, String, String)> = conn
                .query_row(
                    "SELECT node_id, session_id, state, platforms_json, project_ids_json
                     FROM qa_nodes WHERE session_id = ?1 LIMIT 1",
                    [sid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            if let Some(found) = by_sess {
                if found.0 != nid {
                    return Err(DbError::Forbidden {
                        code: "qa_node_identity_mismatch",
                        message: "QA nodeId does not match authenticated session".to_string(),
                    });
                }
                Some(found)
            } else {
                let by_node: Option<(String, String, String, String, String)> = conn
                    .query_row(
                        "SELECT node_id, session_id, state, platforms_json, project_ids_json
                         FROM qa_nodes WHERE node_id = ?1 LIMIT 1",
                        [nid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()?;
                if let Some(found) = by_node {
                    if found.1 != sid {
                        return Err(DbError::Forbidden {
                            code: "qa_node_identity_mismatch",
                            message: "QA sessionId does not match registered node".to_string(),
                        });
                    }
                    Some(found)
                } else {
                    None
                }
            }
        }
        (Some(nid), None) => conn
            .query_row(
                "SELECT node_id, session_id, state, platforms_json, project_ids_json
                 FROM qa_nodes WHERE node_id = ?1 LIMIT 1",
                [nid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?,
        (None, Some(sid)) => conn
            .query_row(
                "SELECT node_id, session_id, state, platforms_json, project_ids_json
                 FROM qa_nodes WHERE session_id = ?1 LIMIT 1",
                [sid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?,
        (None, None) => conn
            .query_row(
                "SELECT node_id, session_id, state, platforms_json, project_ids_json
                 FROM qa_nodes WHERE state = 'active'
                 ORDER BY COALESCE(last_seen_mono_ms, 0) DESC, updated_at DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?,
    };

    let Some((found_id, _, state, plats_raw, proj_raw)) = row else {
        return Err(DbError::Forbidden {
            code: "qa_node_unauthorized",
            message: "QA node is not registered".to_string(),
        });
    };
    if state != "active" {
        return Err(DbError::Forbidden {
            code: "qa_node_revoked",
            message: "QA node is revoked".to_string(),
        });
    }
    Ok((
        found_id,
        parse_string_vec(Some(&plats_raw)),
        parse_string_vec(Some(&proj_raw)),
    ))
}

fn touch_node_on_conn(
    conn: &Connection,
    node_id: &str,
    now: &str,
    mono: i64,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE qa_nodes SET last_seen_at = ?1, last_seen_mono_ms = ?2, updated_at = ?1 WHERE node_id = ?3",
        params![now, mono, node_id],
    )?;
    Ok(())
}

type AttemptLeaseRow = (
    String,
    String,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn find_attempt_for_lease_action(
    conn: &Connection,
    request_id: Option<&str>,
    platform: Option<&str>,
    attempt: Option<i64>,
    lease_id: Option<&str>,
) -> Result<Option<AttemptLeaseRow>, DbError> {
    if let (Some(rid), Some(plat), Some(att)) = (request_id, platform, attempt) {
        validate_qa_platform(plat)?;
        validate_qa_attempt_number(att)?;
        return conn
            .query_row(
                "SELECT request_id, platform, attempt, state, lease_id, leased_by_node_id, stop_requested_at, result_sha256
                 FROM qa_attempts WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 LIMIT 1",
                params![rid, plat, att],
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
            .optional()
            .map_err(DbError::from);
    }
    if let Some(lid) = lease_id {
        if let Some(row) = conn
            .query_row(
                "SELECT request_id, platform, attempt, state, lease_id, leased_by_node_id, stop_requested_at, result_sha256
                 FROM qa_attempts WHERE lease_id = ?1 LIMIT 1",
                params![lid],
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
            .optional()?
        {
            return Ok(Some(row));
        }
        if let Some((rid, plat, att)) = conn
            .query_row(
                "SELECT request_id, platform, attempt FROM qa_job_leases WHERE lease_id = ?1 LIMIT 1",
                params![lid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
            )
            .optional()?
        {
            return conn
                .query_row(
                    "SELECT request_id, platform, attempt, state, lease_id, leased_by_node_id, stop_requested_at, result_sha256
                     FROM qa_attempts WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 LIMIT 1",
                    params![rid, plat, att],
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
                .optional()
                .map_err(DbError::from);
        }
        return Ok(None);
    }
    Err(DbError::InvalidInput {
        code: "invalid_request",
        message: "Either (requestId, platform, attempt) or leaseId is required".to_string(),
    })
}

fn check_lease_match_on_conn(
    conn: &Connection,
    attempt_row: &AttemptLeaseRow,
    supplied_lease_id: Option<&str>,
    supplied_node_id: Option<&str>,
    allow_completed_lease: bool,
) -> Result<(), DbError> {
    let Some(lid) = supplied_lease_id else {
        if attempt_row.4.is_some() {
            return Err(DbError::Conflict {
                code: "stale_lease",
                message: "Active lease requires matching leaseId".to_string(),
            });
        }
        if supplied_node_id.is_some() {
            return Err(DbError::Forbidden {
                code: "lease_owner_mismatch",
                message: "QA node lifecycle actions require a matching leaseId".to_string(),
            });
        }
        return Ok(());
    };
    if let Some(active_lid) = attempt_row.4.as_deref() {
        if active_lid != lid {
            return Err(DbError::Conflict {
                code: "stale_lease",
                message: "Lease ID does not match active attempt lease".to_string(),
            });
        }
        if let Some(nid) = supplied_node_id
            && attempt_row.5.as_deref() != Some(nid)
        {
            return Err(DbError::Forbidden {
                code: "lease_owner_mismatch",
                message: "Lease belongs to a different QA node".to_string(),
            });
        }
        return Ok(());
    }
    if allow_completed_lease {
        let lease_row: Option<(String, String)> = conn
            .query_row(
                "SELECT node_id, state FROM qa_job_leases
                 WHERE lease_id = ?1 AND request_id = ?2 AND platform = ?3 AND attempt = ?4 LIMIT 1",
                params![lid, attempt_row.0, attempt_row.1, attempt_row.2],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((owner_node, lease_state)) = lease_row
            && lease_state == "completed"
        {
            if let Some(nid) = supplied_node_id
                && owner_node != nid
            {
                return Err(DbError::Forbidden {
                    code: "lease_owner_mismatch",
                    message: "Lease belongs to a different QA node".to_string(),
                });
            }
            return Ok(());
        }
    }
    Err(DbError::Conflict {
        code: "stale_lease",
        message: "Lease is invalid or expired".to_string(),
    })
}

fn check_attempt_device(
    conn: &Connection,
    request_id: &str,
    platform: &str,
    attempt: i64,
    node_id: Option<&str>,
    supplied_device: Option<&str>,
) -> Result<Option<String>, DbError> {
    let (pinned, simulators): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT a.device_id, CASE WHEN a.state = 'leased' THEN n.simulators_json END
             FROM qa_attempts a JOIN qa_nodes n ON n.node_id = a.leased_by_node_id
             WHERE a.request_id = ?1 AND a.platform = ?2 AND a.attempt = ?3
               AND n.node_id = ?4 AND n.state = 'active'",
            params![request_id, platform, attempt, node_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::Forbidden {
            code: "lease_owner_mismatch",
            message: "A matching active QA node is required".to_string(),
        })?;
    let expected = if let Some(raw) = simulators {
        parse_simulators_vec(Some(&raw))
            .iter()
            .filter(|device| device["platform"] == platform)
            .filter_map(|device| device["udidOrAvd"].as_str())
            .find(|id| !id.is_empty() && supplied_device.is_none_or(|supplied| supplied == *id))
            .map(str::to_owned)
    } else {
        pinned
    };
    if supplied_device.is_some() && supplied_device != expected.as_deref() {
        return Err(DbError::Conflict {
            code: "report_target_mismatch",
            message: "deviceId does not match the registered device for this QA attempt".to_string(),
        });
    }
    Ok(expected)
}

fn check_evidence_devices(
    input: &Value,
    platform: &str,
    pinned: Option<&str>,
) -> Result<(), DbError> {
    let test_ids = input["tests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|test| test.get("deviceId"));
    let device_ids = input["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|device| device.get("platform").is_none_or(|p| p == platform))
        .filter_map(|device| device.get("id"));
    for id in test_ids.chain(device_ids) {
        if !id
            .as_str()
            .is_some_and(|s| !s.trim().is_empty() && Some(s.trim()) == pinned)
        {
            return Err(DbError::Conflict {
                code: "report_target_mismatch",
                message: "Evidence device does not match the QA attempt".to_string(),
            });
        }
    }
    Ok(())
}

struct ParsedReportInput {
    body_request_id: Option<String>,
    body_platform: Option<String>,
    body_attempt: Option<i64>,
    lease_id: Option<String>,
    node_id: Option<String>,
    verdict_raw: Option<String>,
    code: Option<String>,
    reason_code: Option<String>,
    built_commit_sha: Option<String>,
    checkout_sha: Option<String>,
    artifact_sha256: Option<String>,
    installed_sha256: Option<String>,
    app_qa_run_id: Option<String>,
    device_id: Option<String>,
    device_name: Option<String>,
    os_version: Option<String>,
    required_test_ids: Option<Vec<String>>,
    tests: Option<Vec<Value>>,
    failed_step: Option<String>,
    result_sha256: Option<String>,
}

fn parse_report_input(input: &Value) -> Result<ParsedReportInput, DbError> {
    let opt_str = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    let verdict_raw = match input.get("verdict").or_else(|| input.get("status")) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(normalize_qa_verdict(s)?.to_string()),
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_verdict",
                message: "verdict must be a string".to_string(),
            });
        }
    };
    let reason_code = match input.get("reasonCode") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => Some(normalize_qa_reason_code(s)?.to_string()),
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_reason_code",
                message: "reasonCode must be a string".to_string(),
            });
        }
    };
    let required_test_ids = input["requiredTestIds"].as_array().and_then(|ids| {
        ids.iter()
            .map(|id| {
                id.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .collect::<Option<Vec<_>>>()
    });
    let tests = input
        .get("tests")
        .and_then(Value::as_array)
        .map(|arr| arr.to_vec());

    let result_sha256 = match input.get("resultSha256") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if !is_valid_sha256_hex(trimmed) {
                return Err(DbError::InvalidInput {
                    code: "invalid_result_sha256",
                    message: "resultSha256 must be a 64-character hex SHA-256 digest".to_string(),
                });
            }
            Some(trimmed.to_ascii_lowercase())
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_result_sha256",
                message: "resultSha256 must be a string".to_string(),
            });
        }
    };

    Ok(ParsedReportInput {
        body_request_id: opt_str("requestId"),
        body_platform: opt_str("platform"),
        body_attempt: input.get("attempt").and_then(Value::as_i64),
        lease_id: opt_str("leaseId"),
        node_id: opt_str("nodeId"),
        verdict_raw,
        code: opt_str("code"),
        reason_code,
        built_commit_sha: opt_str("builtCommitSha"),
        checkout_sha: opt_str("checkoutSha"),
        artifact_sha256: opt_str("artifactSha256"),
        installed_sha256: opt_str("installedSha256"),
        app_qa_run_id: opt_str("appQaRunId"),
        device_id: opt_str("deviceId"),
        device_name: opt_str("deviceName"),
        os_version: opt_str("osVersion"),
        required_test_ids,
        tests,
        failed_step: opt_str("failedStep"),
        result_sha256,
    })
}

struct BindingEvaluation {
    verdict: String,
    code: Option<String>,
    reason_code: Option<String>,
    normalized_tests: Vec<Value>,
    failed_step: Option<String>,
    binding_chain: Option<Value>,
}

fn evaluate_binding_and_verdict(
    request_id: &str,
    platform: &str,
    attempt: i64,
    approved_commit_sha: &str,
    expected_artifact_sha256: Option<&str>,
    catalog_ids: &[&str],
    parsed: &ParsedReportInput,
) -> BindingEvaluation {
    let requested_verdict = parsed.verdict_raw.as_deref().unwrap_or("PASS");

    let has_evidence_metadata = parsed.built_commit_sha.is_some()
        || parsed.checkout_sha.is_some()
        || parsed.artifact_sha256.is_some()
        || parsed.installed_sha256.is_some()
        || parsed.app_qa_run_id.is_some()
        || parsed.required_test_ids.is_some()
        || parsed.tests.is_some();

    let mut normalized_tests = Vec::new();
    if let Some(raw_tests) = &parsed.tests {
        for item in raw_tests {
            let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let raw_st = item
                .get("status")
                .or_else(|| item.get("verdict"))
                .and_then(Value::as_str)
                .unwrap_or("BLOCKED");
            let st = normalize_qa_verdict(raw_st).unwrap_or("BLOCKED");
            let mut obj = json!({ "id": id, "status": st });
            if let Some(map) = obj.as_object_mut() {
                if let Some(msg) = item.get("message").and_then(Value::as_str) {
                    map.insert("message".to_string(), json!(msg));
                }
                if let Some(dur) = item.get("durationMs").and_then(Value::as_u64) {
                    map.insert("durationMs".to_string(), json!(dur));
                }
            }
            normalized_tests.push(obj);
        }
    }

    let build_chain_json = |matched: bool| -> Value {
        let mut chain = json!({
            "approvedSha": approved_commit_sha,
            "checkoutSha": parsed.checkout_sha,
            "builtSha": parsed.built_commit_sha,
            "installedSha": parsed.installed_sha256,
            "runId": parsed.app_qa_run_id,
            "matched": matched,
        });
        if let (Some(expected), Some(map)) = (expected_artifact_sha256, chain.as_object_mut()) {
            map.insert("expectedArtifactSha256".to_string(), json!(expected));
        }
        chain
    };

    if !has_evidence_metadata {
        if requested_verdict == "PASS" {
            return BindingEvaluation {
                verdict: "BLOCKED".to_string(),
                code: Some("binding_mismatch".to_string()),
                reason_code: Some("binding_mismatch".to_string()),
                normalized_tests,
                failed_step: parsed.failed_step.clone(),
                binding_chain: Some(build_chain_json(false)),
            };
        }
        let reason_code = match requested_verdict {
            "BLOCKED" => parsed.reason_code.clone(),
            "unknown" => parsed
                .reason_code
                .clone()
                .or_else(|| Some("interrupted".to_string())),
            _ => parsed.reason_code.clone(),
        };
        return BindingEvaluation {
            verdict: requested_verdict.to_string(),
            code: parsed.code.clone(),
            reason_code,
            normalized_tests,
            failed_step: parsed.failed_step.clone(),
            binding_chain: None,
        };
    }

    let expected_run_id = format!("dq-{request_id}-{platform}-{attempt}");
    let commit_ok = parsed
        .built_commit_sha
        .as_deref()
        .is_some_and(|b| b.eq_ignore_ascii_case(approved_commit_sha));
    let checkout_ok = parsed
        .checkout_sha
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case(approved_commit_sha));
    let expected_artifact_ok = expected_artifact_sha256.is_none_or(|exp| {
        parsed
            .artifact_sha256
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(exp))
            && parsed
                .installed_sha256
                .as_deref()
                .is_some_and(|i| i.eq_ignore_ascii_case(exp))
    });
    let artifact_ok = matches!(
        (
            parsed.artifact_sha256.as_deref(),
            parsed.installed_sha256.as_deref()
        ),
        (Some(a), Some(i))
            if is_valid_sha256_hex(a) && is_valid_sha256_hex(i) && a.eq_ignore_ascii_case(i)
    ) && expected_artifact_ok;
    let run_id_ok = parsed
        .app_qa_run_id
        .as_deref()
        .is_some_and(|r| r == expected_run_id);
    let chain_links_matched =
        commit_ok && checkout_ok && artifact_ok && run_id_ok && parsed.device_id.is_some();

    if matches!(requested_verdict, "BLOCKED" | "unknown") {
        let reason = parsed.reason_code.clone().or_else(|| {
            if !chain_links_matched {
                Some("binding_mismatch".to_string())
            } else if requested_verdict == "unknown" {
                Some("interrupted".to_string())
            } else {
                Some("infra_error".to_string())
            }
        });
        return BindingEvaluation {
            verdict: requested_verdict.to_string(),
            code: parsed.code.clone().or_else(|| reason.clone()),
            reason_code: reason,
            normalized_tests,
            failed_step: parsed.failed_step.clone(),
            binding_chain: Some(build_chain_json(chain_links_matched)),
        };
    }

    if !chain_links_matched {
        return BindingEvaluation {
            verdict: "BLOCKED".to_string(),
            code: Some("binding_mismatch".to_string()),
            reason_code: Some("binding_mismatch".to_string()),
            normalized_tests,
            failed_step: parsed.failed_step.clone(),
            binding_chain: Some(build_chain_json(false)),
        };
    }

    let req_ids = parsed.required_test_ids.as_deref().unwrap_or(&[]);
    if catalog_ids.is_empty()
        || req_ids.len() != catalog_ids.len()
        || !catalog_ids.iter().all(|id| req_ids.iter().any(|r| r == *id))
    {
        let code = if catalog_ids.is_empty() || !req_ids.is_empty() {
            "suite_mismatch"
        } else {
            "required_missing"
        };
        return BindingEvaluation {
            verdict: "BLOCKED".to_string(),
            code: Some(code.to_string()),
            reason_code: Some("required_missing".to_string()),
            normalized_tests,
            failed_step: parsed.failed_step.clone(),
            binding_chain: Some(build_chain_json(false)),
        };
    }

    let mut test_status_by_id: HashMap<&str, &str> = HashMap::new();
    for t in &normalized_tests {
        if let (Some(id), Some(st)) = (
            t.get("id").and_then(Value::as_str),
            t.get("status").and_then(Value::as_str),
        ) {
            test_status_by_id
                .entry(id)
                .and_modify(|previous| {
                    if *previous == "PASS" || st == "FAIL" {
                        *previous = st;
                    }
                })
                .or_insert(st);
        }
    }

    let mut first_failed: Option<String> = None;
    let mut first_blocked: Option<String> = None;
    for req_id in req_ids {
        let Some(st) = test_status_by_id.get(req_id.as_str()).copied() else {
            return BindingEvaluation {
                verdict: "BLOCKED".to_string(),
                code: Some("required_missing".to_string()),
                reason_code: Some("required_missing".to_string()),
                normalized_tests,
                failed_step: parsed.failed_step.clone().or_else(|| Some(req_id.clone())),
                binding_chain: Some(build_chain_json(false)),
            };
        };
        if st == "FAIL" && first_failed.is_none() {
            first_failed = Some(req_id.clone());
        } else if st != "PASS" && first_blocked.is_none() {
            first_blocked = Some(req_id.clone());
        }
    }

    if let Some(failed_id) = first_failed {
        return BindingEvaluation {
            verdict: "FAIL".to_string(),
            code: parsed
                .code
                .clone()
                .or_else(|| Some("test_failed".to_string())),
            reason_code: parsed.reason_code.clone(),
            normalized_tests,
            failed_step: parsed.failed_step.clone().or(Some(failed_id)),
            binding_chain: Some(build_chain_json(true)),
        };
    }

    if let Some(blocked_id) = first_blocked {
        let reason = parsed
            .reason_code
            .clone()
            .unwrap_or_else(|| "no_report".to_string());
        return BindingEvaluation {
            verdict: "BLOCKED".to_string(),
            code: Some(reason.clone()),
            reason_code: Some(reason),
            normalized_tests,
            failed_step: parsed.failed_step.clone().or(Some(blocked_id)),
            binding_chain: Some(build_chain_json(true)),
        };
    }

    if requested_verdict == "FAIL" {
        return BindingEvaluation {
            verdict: "FAIL".to_string(),
            code: parsed
                .code
                .clone()
                .or_else(|| Some("test_failed".to_string())),
            reason_code: parsed.reason_code.clone(),
            normalized_tests,
            failed_step: parsed.failed_step.clone(),
            binding_chain: Some(build_chain_json(true)),
        };
    }

    BindingEvaluation {
        verdict: "PASS".to_string(),
        code: parsed.code.clone(),
        reason_code: None,
        normalized_tests,
        failed_step: parsed.failed_step.clone(),
        binding_chain: Some(build_chain_json(true)),
    }
}

impl DeskDb {
    /// Registers or refreshes a Mac QA runner node in `qa_nodes`.
    pub fn register_qa_node(&self, input: &Value) -> Result<Value, DbError> {
        let now = now_iso();
        let mono = now_mono_ms();
        let requested_node_id = input
            .get("nodeId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let session_id = input
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| requested_node_id.clone())
            .unwrap_or_else(|| format!("qa-sess-{}", new_uuid()));
        let label = input
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("QA Node")
            .to_string();
        let platforms = normalize_platforms_from_value(input.get("platforms"), true)?;
        let project_ids = normalize_string_list_from_value(input.get("projectIds"));
        let simulators = normalize_simulators_from_value(input.get("simulators"));
        let platforms_json = serde_json::to_string(&platforms)?;
        let project_ids_json = serde_json::to_string(&project_ids)?;
        let simulators_json = serde_json::to_string(&simulators)?;

        self.with_conn(|conn| {
            let node_id = with_write_tx(conn, |tx| {
                let existing_by_sess: Option<(String, String)> = tx
                    .query_row(
                        "SELECT node_id, state FROM qa_nodes WHERE session_id = ?1 LIMIT 1",
                        [&session_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((ref existing_nid, ref existing_state)) = existing_by_sess {
                    if existing_state == "revoked" {
                        return Err(DbError::Forbidden {
                            code: "qa_node_revoked",
                            message: "QA node session is revoked".to_string(),
                        });
                    }
                    if let Some(ref req_nid) = requested_node_id
                        && req_nid != existing_nid
                    {
                        return Err(DbError::Forbidden {
                            code: "qa_node_identity_mismatch",
                            message: "QA nodeId does not match authenticated session".to_string(),
                        });
                    }
                }
                if let Some(ref req_nid) = requested_node_id {
                    let owner_sess: Option<String> = tx
                        .query_row(
                            "SELECT session_id FROM qa_nodes WHERE node_id = ?1 LIMIT 1",
                            [req_nid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(ref existing_sid) = owner_sess
                        && existing_sid != &session_id
                    {
                        return Err(DbError::Forbidden {
                            code: "qa_node_identity_mismatch",
                            message: "QA nodeId is already bound to another session".to_string(),
                        });
                    }
                }
                let node_id = existing_by_sess
                    .map(|(nid, _)| nid)
                    .or(requested_node_id)
                    .unwrap_or_else(|| format!("qa-node-{}", new_uuid()));
                tx.execute(
                    "INSERT INTO qa_nodes (
                        node_id, session_id, label, platforms_json, project_ids_json,
                        simulators_json, state, last_seen_at, last_seen_mono_ms, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'active', ?7, ?8, ?7, ?7)
                    ON CONFLICT(session_id) DO UPDATE SET
                        label = excluded.label,
                        platforms_json = excluded.platforms_json,
                        project_ids_json = excluded.project_ids_json,
                        simulators_json = excluded.simulators_json,
                        state = 'active',
                        last_seen_at = excluded.last_seen_at,
                        last_seen_mono_ms = excluded.last_seen_mono_ms,
                        updated_at = excluded.updated_at",
                    params![
                        node_id,
                        session_id,
                        label,
                        platforms_json,
                        project_ids_json,
                        simulators_json,
                        now,
                        mono
                    ],
                )?;
                let actual_id: String = tx.query_row(
                    "SELECT node_id FROM qa_nodes WHERE session_id = ?1 LIMIT 1",
                    [&session_id],
                    |r| r.get(0),
                )?;
                Ok(actual_id)
            })?;
            let node = conn.query_row(
                "SELECT node_id, session_id, label, platforms_json, project_ids_json, state,
                        last_seen_at, last_seen_mono_ms, created_at, updated_at, simulators_json
                 FROM qa_nodes WHERE node_id = ?1 LIMIT 1",
                [&node_id],
                |r| row_to_qa_node_json(r, mono),
            )?;
            Ok(json!({
                "ok": true,
                "node": node,
                "nodeId": node["nodeId"],
                "sessionId": node["sessionId"],
                "state": node["state"],
                "online": node["online"],
            }))
        })
    }

    /// Lists all registered QA nodes and whether at least one active node is currently online.
    pub fn list_qa_nodes(&self) -> Result<Value, DbError> {
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let mut stmt = conn.prepare(
                "SELECT node_id, session_id, label, platforms_json, project_ids_json, state,
                        last_seen_at, last_seen_mono_ms, created_at, updated_at, simulators_json
                 FROM qa_nodes ORDER BY created_at ASC",
            )?;
            let nodes = stmt
                .query_map([], |r| row_to_qa_node_json(r, mono))?
                .collect::<Result<Vec<_>, _>>()?;
            let any_online = nodes
                .iter()
                .any(|n| n.get("online").and_then(Value::as_bool) == Some(true));
            Ok(json!({
                "nodes": nodes,
                "anyOnline": any_online,
            }))
        })
    }

    /// Sweeps expired QA leases using the process monotonic clock.
    pub fn sweep_expired_qa_leases(&self) -> Result<(usize, usize), DbError> {
        self.sweep_expired_qa_leases_at(now_mono_ms())
    }

    /// Sweeps expired QA leases at an explicit monotonic timestamp (useful for deterministic tests).
    pub fn sweep_expired_qa_leases_at(
        &self,
        current_mono_ms: i64,
    ) -> Result<(usize, usize), DbError> {
        self.with_conn(|conn| sweep_expired_qa_leases_on_conn(conn, current_mono_ms))
    }

    /// Records a QA node heartbeat and optionally extends an active job lease.
    pub fn heartbeat_qa_node(&self, input: &Value) -> Result<Value, DbError> {
        if input
            .get("leaseId")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
        {
            return self.heartbeat_qa_job_lease(
                input.get("requestId").and_then(Value::as_str),
                input.get("platform").and_then(Value::as_str),
                input.get("attempt").and_then(Value::as_i64),
                input,
            );
        }
        let now = now_iso();
        let mono = now_mono_ms();
        let node_id = input.get("nodeId").and_then(Value::as_str);
        let session_id = input.get("sessionId").and_then(Value::as_str);
        let simulators_json = input
            .get("simulators")
            .map(|v| serde_json::to_string(&normalize_simulators_from_value(Some(v))))
            .transpose()?;
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let (nid, _, _) = resolve_active_node_on_conn(conn, node_id, session_id)?;
            with_write_tx(conn, |tx| {
                touch_node_on_conn(tx, &nid, &now, mono)?;
                if let Some(ref sims) = simulators_json {
                    tx.execute(
                        "UPDATE qa_nodes SET simulators_json = ?1 WHERE node_id = ?2",
                        params![sims, nid],
                    )?;
                }
                Ok(())
            })?;
            Ok(json!({
                "ok": true,
                "nodeId": nid,
                "online": true,
                "lastSeenAt": now,
            }))
        })
    }

    /// Atomically claims the oldest queued attempt for an approved, non-discarded QA request.
    pub fn claim_qa_job(&self, input: &Value) -> Result<Value, DbError> {
        let now = now_iso();
        let mono = now_mono_ms();
        let ttl_ms = resolve_ttl_ms(input);
        let deadline_mono = mono.saturating_add(ttl_ms);
        let req_node_id = input.get("nodeId").and_then(Value::as_str);
        let req_session_id = input.get("sessionId").and_then(Value::as_str);
        let req_platforms = normalize_platforms_from_value(input.get("platforms"), false)?;
        let req_projects = normalize_string_list_from_value(input.get("projectIds"));
        let enforce_project_allowlist = input
            .get("enforceProjectAllowlist")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let (node_id, node_platforms, node_projects) =
                resolve_active_node_on_conn(conn, req_node_id, req_session_id)?;

            let allowed_platforms: Vec<String> = if req_platforms.is_empty() {
                node_platforms
            } else {
                req_platforms
                    .into_iter()
                    .filter(|p| node_platforms.contains(p))
                    .collect()
            };
            if allowed_platforms.is_empty() {
                with_write_tx(conn, |tx| touch_node_on_conn(tx, &node_id, &now, mono))?;
                return Ok(json!({ "job": Value::Null }));
            }

            let allowed_projects: Option<Vec<String>> = if enforce_project_allowlist {
                if node_projects.is_empty() {
                    Some(Vec::new())
                } else if req_projects.is_empty() {
                    Some(node_projects)
                } else {
                    Some(
                        req_projects
                            .into_iter()
                            .filter(|p| node_projects.contains(p))
                            .collect(),
                    )
                }
            } else {
                match (node_projects.is_empty(), req_projects.is_empty()) {
                    (true, true) => None,
                    (false, true) => Some(node_projects),
                    (true, false) => Some(req_projects),
                    (false, false) => Some(
                        req_projects
                            .into_iter()
                            .filter(|p| node_projects.contains(p))
                            .collect(),
                    ),
                }
            };
            if allowed_projects.as_ref().is_some_and(Vec::is_empty) {
                with_write_tx(conn, |tx| touch_node_on_conn(tx, &node_id, &now, mono))?;
                return Ok(json!({ "job": Value::Null }));
            }

            with_write_tx(conn, |tx| {
                touch_node_on_conn(tx, &node_id, &now, mono)?;

                let mut leased_stmt = tx.prepare(
                    "SELECT a.request_id, a.platform, a.attempt, a.lease_id,
                            r.project_id, r.af_run, r.commit_sha, r.suite_id, r.suite_version,
                            r.expected_artifacts_json
                     FROM qa_attempts a
                     JOIN qa_requests r ON r.request_id = a.request_id
                     WHERE a.state = 'leased'
                       AND a.leased_by_node_id = ?1
                       AND a.stop_requested_at IS NULL
                       AND r.state = 'approved'
                       AND r.discarded_at IS NULL
                     ORDER BY a.created_at ASC, a.attempt ASC",
                )?;
                let existing_leased = leased_stmt
                    .query_map([&node_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                            r.get::<_, String>(8)?,
                            r.get::<_, String>(9)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(leased_stmt);

                for (
                    req_id,
                    plat,
                    att,
                    lease_opt,
                    proj_id,
                    af_run,
                    commit_sha,
                    suite_id,
                    suite_ver,
                    expected_artifacts_json,
                ) in existing_leased
                {
                    let Some(lease_id) = lease_opt else {
                        continue;
                    };
                    if !allowed_platforms.contains(&plat) {
                        continue;
                    }
                    if allowed_projects
                        .as_ref()
                        .is_some_and(|projs| !projs.contains(&proj_id))
                    {
                        continue;
                    }
                    tx.execute(
                        "UPDATE qa_attempts SET lease_expires_mono_ms = ?1, updated_at = ?2
                         WHERE request_id = ?3 AND platform = ?4 AND attempt = ?5 AND lease_id = ?6",
                        params![deadline_mono, now, req_id, plat, att, lease_id],
                    )?;
                    tx.execute(
                        "UPDATE qa_job_leases SET expires_mono_ms = ?1, last_heartbeat_at = ?2
                         WHERE lease_id = ?3 AND state = 'active'",
                        params![deadline_mono, now, lease_id],
                    )?;
                    return Ok(build_claimed_job_json(ClaimedJobFields {
                        req_id: &req_id,
                        plat: &plat,
                        att,
                        lease_id: &lease_id,
                        node_id: &node_id,
                        proj_id: &proj_id,
                        af_run: &af_run,
                        commit_sha: &commit_sha,
                        suite_id: &suite_id,
                        suite_ver: &suite_ver,
                        expected_artifacts_json: &expected_artifacts_json,
                        ttl_ms,
                    }));
                }

                let mut queued_stmt = tx.prepare(
                    "SELECT a.request_id, a.platform, a.attempt,
                            r.project_id, r.af_run, r.commit_sha, r.suite_id, r.suite_version,
                            r.expected_artifacts_json
                     FROM qa_attempts a
                     JOIN qa_requests r ON r.request_id = a.request_id
                     WHERE a.state = 'queued'
                       AND a.stop_requested_at IS NULL
                       AND r.state = 'approved'
                       AND r.discarded_at IS NULL
                     ORDER BY a.created_at ASC, a.attempt ASC",
                )?;
                let candidates = queued_stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                            r.get::<_, String>(8)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(queued_stmt);

                for (
                    req_id,
                    plat,
                    att,
                    proj_id,
                    af_run,
                    commit_sha,
                    suite_id,
                    suite_ver,
                    expected_artifacts_json,
                ) in candidates
                {
                    if !allowed_platforms.contains(&plat) {
                        continue;
                    }
                    if allowed_projects
                        .as_ref()
                        .is_some_and(|projs| !projs.contains(&proj_id))
                    {
                        continue;
                    }
                    let lease_id = format!("lease_{}", new_uuid());
                    let changed = tx.execute(
                        "UPDATE qa_attempts
                         SET state = 'leased',
                             lease_id = ?1,
                             leased_by_node_id = ?2,
                             lease_granted_at = ?3,
                             lease_expires_mono_ms = ?4,
                             updated_at = ?3
                         WHERE request_id = ?5 AND platform = ?6 AND attempt = ?7
                           AND state = 'queued' AND stop_requested_at IS NULL",
                        params![lease_id, node_id, now, deadline_mono, req_id, plat, att],
                    )?;
                    if changed == 1 {
                        tx.execute(
                            "INSERT INTO qa_job_leases (
                                lease_id, request_id, platform, attempt, node_id,
                                granted_at, expires_mono_ms, last_heartbeat_at, state
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?6, 'active')",
                            params![lease_id, req_id, plat, att, node_id, now, deadline_mono],
                        )?;
                        return Ok(build_claimed_job_json(ClaimedJobFields {
                            req_id: &req_id,
                            plat: &plat,
                            att,
                            lease_id: &lease_id,
                            node_id: &node_id,
                            proj_id: &proj_id,
                            af_run: &af_run,
                            commit_sha: &commit_sha,
                            suite_id: &suite_id,
                            suite_ver: &suite_ver,
                            expected_artifacts_json: &expected_artifacts_json,
                            ttl_ms,
                        }));
                    }
                }
                Ok(json!({ "job": Value::Null }))
            })
        })
    }

    /// Transitions a leased attempt to `running` after validating lease ownership and cancellation state.
    pub fn start_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let mono = now_mono_ms();
        let ttl_ms = resolve_ttl_ms(input);
        let deadline_mono = mono.saturating_add(ttl_ms);
        let lease_id = input.get("leaseId").and_then(Value::as_str);
        let node_id = input.get("nodeId").and_then(Value::as_str);

        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            with_write_tx(conn, |tx| {
                let Some(row) =
                    find_attempt_for_lease_action(tx, request_id, platform, attempt, lease_id)?
                else {
                    return Err(DbError::Conflict {
                        code: "stale_lease",
                        message: "Lease is invalid or expired".to_string(),
                    });
                };
                check_lease_match_on_conn(tx, &row, lease_id, node_id, false)?;
                let (rid, plat, att, state, active_lid, owner_node, stop_req, _) = row;

                if let Some(nid) = owner_node.as_deref() {
                    touch_node_on_conn(tx, nid, &now, mono)?;
                }

                if state == "cancelled" {
                    return Err(DbError::Conflict {
                        code: "attempt_cancelled",
                        message: "QA attempt is already cancelled".to_string(),
                    });
                }
                if state == "leased" && stop_req.is_some() {
                    tx.execute(
                        "UPDATE qa_attempts
                         SET state = 'cancelled',
                             lease_id = NULL,
                             leased_by_node_id = NULL,
                             lease_granted_at = NULL,
                             lease_expires_mono_ms = NULL,
                             updated_at = ?1
                         WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4",
                        params![now, rid, plat, att],
                    )?;
                    if let Some(lid) = active_lid.as_deref() {
                        tx.execute(
                            "UPDATE qa_job_leases SET state = 'released', released_at = ?1 WHERE lease_id = ?2",
                            params![now, lid],
                        )?;
                    }
                    return Err(DbError::Conflict {
                        code: "attempt_cancelled",
                        message: "QA attempt was cancelled before start".to_string(),
                    });
                }
                if state == "leased" || state == "running" {
                    let device_id = check_attempt_device(
                        tx,
                        &rid,
                        &plat,
                        att,
                        node_id,
                        input.get("deviceId").map(|v| v.as_str().unwrap_or_default().trim()),
                    )?;
                    tx.execute(
                        "UPDATE qa_attempts
                         SET state = 'running', lease_expires_mono_ms = ?1, updated_at = ?2,
                             device_id = ?6
                         WHERE request_id = ?3 AND platform = ?4 AND attempt = ?5",
                        params![deadline_mono, now, rid, plat, att, device_id],
                    )?;
                    if let Some(lid) = active_lid.as_deref() {
                        tx.execute(
                            "UPDATE qa_job_leases SET expires_mono_ms = ?1, last_heartbeat_at = ?2
                             WHERE lease_id = ?3 AND state = 'active'",
                            params![deadline_mono, now, lid],
                        )?;
                    }
                    return Ok(json!({
                        "ok": true,
                        "requestId": rid,
                        "platform": plat,
                        "attempt": att,
                        "state": "running",
                        "cancelRequested": stop_req.is_some(),
                        "leaseExpiresInMs": ttl_ms,
                    }));
                }
                Err(DbError::Conflict {
                    code: "stale_lease",
                    message: format!("Cannot start QA attempt in state '{state}'"),
                })
            })
        })
    }

    /// Renews an active `leased` or `running` QA attempt lease.
    pub fn heartbeat_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let mono = now_mono_ms();
        let ttl_ms = resolve_ttl_ms(input);
        let deadline_mono = mono.saturating_add(ttl_ms);
        let lease_id = input.get("leaseId").and_then(Value::as_str);
        let node_id = input.get("nodeId").and_then(Value::as_str);

        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            with_write_tx(conn, |tx| {
                let Some(row) =
                    find_attempt_for_lease_action(tx, request_id, platform, attempt, lease_id)?
                else {
                    return Err(DbError::Conflict {
                        code: "stale_lease",
                        message: "Lease is invalid or expired".to_string(),
                    });
                };
                check_lease_match_on_conn(tx, &row, lease_id, node_id, false)?;
                let (rid, plat, att, state, active_lid, owner_node, stop_req, _) = row;

                if state == "cancelled" {
                    return Err(DbError::Conflict {
                        code: "attempt_cancelled",
                        message: "QA attempt is already cancelled".to_string(),
                    });
                }
                if state != "leased" && state != "running" {
                    return Err(DbError::Conflict {
                        code: "stale_lease",
                        message: format!("Lease is not active in state '{state}'"),
                    });
                }
                tx.execute(
                    "UPDATE qa_attempts SET lease_expires_mono_ms = ?1, updated_at = ?2
                     WHERE request_id = ?3 AND platform = ?4 AND attempt = ?5",
                    params![deadline_mono, now, rid, plat, att],
                )?;
                if let Some(lid) = active_lid.as_deref() {
                    tx.execute(
                        "UPDATE qa_job_leases SET expires_mono_ms = ?1, last_heartbeat_at = ?2
                         WHERE lease_id = ?3 AND state = 'active'",
                        params![deadline_mono, now, lid],
                    )?;
                }
                if let Some(nid) = owner_node.as_deref() {
                    touch_node_on_conn(tx, nid, &now, mono)?;
                }
                Ok(json!({
                    "ok": true,
                    "requestId": rid,
                    "platform": plat,
                    "attempt": att,
                    "state": state,
                    "cancelRequested": stop_req.is_some(),
                    "leaseExpiresInMs": ttl_ms,
                }))
            })
        })
    }

    /// Releases an unstarted (`leased` or `unknown`) QA attempt lease back to `queued` or `cancelled`.
    pub fn release_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let mono = now_mono_ms();
        let lease_id = input.get("leaseId").and_then(Value::as_str);
        let node_id = input.get("nodeId").and_then(Value::as_str);

        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let (rid, plat, att) = with_write_tx(conn, |tx| {
                let Some(row) =
                    find_attempt_for_lease_action(tx, request_id, platform, attempt, lease_id)?
                else {
                    return Err(DbError::Conflict {
                        code: "stale_lease",
                        message: "Lease is invalid or expired".to_string(),
                    });
                };
                check_lease_match_on_conn(tx, &row, lease_id, node_id, false)?;
                let (rid, plat, att, state, active_lid, owner_node, stop_req, _) = row;
                if state != "leased" && state != "unknown" {
                    return Err(DbError::Conflict {
                        code: "invalid_attempt_state",
                        message: format!("Cannot release QA attempt in state '{state}'"),
                    });
                }
                let next_state = if stop_req.is_some() {
                    "cancelled"
                } else {
                    "queued"
                };
                tx.execute(
                    "UPDATE qa_attempts
                     SET state = ?1,
                         verdict = NULL,
                         code = NULL,
                         reason_code = NULL,
                         device_id = NULL,
                         lease_id = NULL,
                         leased_by_node_id = NULL,
                         lease_granted_at = NULL,
                         lease_expires_mono_ms = NULL,
                         updated_at = ?2
                     WHERE request_id = ?3 AND platform = ?4 AND attempt = ?5",
                    params![next_state, now, rid, plat, att],
                )?;
                if let Some(lid) = active_lid.as_deref() {
                    tx.execute(
                        "UPDATE qa_job_leases SET state = 'released', released_at = ?1 WHERE lease_id = ?2",
                        params![now, lid],
                    )?;
                }
                if let Some(nid) = owner_node.as_deref() {
                    touch_node_on_conn(tx, nid, &now, mono)?;
                }
                Ok((rid, plat, att))
            })?;
            get_qa_attempt_on_conn(conn, &rid, &plat, att)
        })
    }

    /// Acknowledges cancellation from the QA runner and releases the attempt lease.
    pub fn cancel_ack_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let mono = now_mono_ms();
        let lease_id = input.get("leaseId").and_then(Value::as_str);
        let node_id = input.get("nodeId").and_then(Value::as_str);

        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let (rid, plat, att) = with_write_tx(conn, |tx| {
                let Some(row) =
                    find_attempt_for_lease_action(tx, request_id, platform, attempt, lease_id)?
                else {
                    return Err(DbError::Conflict {
                        code: "stale_lease",
                        message: "Lease is invalid or expired".to_string(),
                    });
                };
                check_lease_match_on_conn(tx, &row, lease_id, node_id, false)?;
                let (rid, plat, att, state, active_lid, owner_node, _, _) = row;
                if state == "reported" {
                    return Err(DbError::Conflict {
                        code: "attempt_already_reported",
                        message: "Cannot cancel an already reported QA attempt".to_string(),
                    });
                }
                if state != "cancelled" {
                    tx.execute(
                        "UPDATE qa_attempts
                         SET state = 'cancelled',
                             stop_requested_at = COALESCE(stop_requested_at, ?1),
                             lease_id = NULL,
                             leased_by_node_id = NULL,
                             lease_granted_at = NULL,
                             lease_expires_mono_ms = NULL,
                             updated_at = ?1
                         WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4",
                        params![now, rid, plat, att],
                    )?;
                }
                if let Some(lid) = active_lid.as_deref() {
                    tx.execute(
                        "UPDATE qa_job_leases SET state = 'released', released_at = ?1 WHERE lease_id = ?2",
                        params![now, lid],
                    )?;
                }
                if let Some(nid) = owner_node.as_deref() {
                    touch_node_on_conn(tx, nid, &now, mono)?;
                }
                Ok((rid, plat, att))
            })?;
            get_qa_attempt_on_conn(conn, &rid, &plat, att)
        })
    }

    /// Reports a QA attempt result with optional 6-link binding chain verification and first-wins enforcement.
    pub fn report_qa_attempt_with_evidence(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, DbError> {
        let parsed = parse_report_input(input)?;
        let now = now_iso();
        let mono = now_mono_ms();
        let has_evidence_metadata = parsed.built_commit_sha.is_some()
            || parsed.checkout_sha.is_some()
            || parsed.artifact_sha256.is_some()
            || parsed.installed_sha256.is_some()
            || parsed.app_qa_run_id.is_some()
            || parsed.required_test_ids.is_some()
            || parsed.tests.is_some();

        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let (rid, plat, att) = with_write_tx(conn, |tx| {
                let Some(row) = find_attempt_for_lease_action(
                    tx,
                    request_id,
                    platform,
                    attempt,
                    parsed.lease_id.as_deref(),
                )?
                else {
                    if parsed.lease_id.is_some() {
                        return Err(DbError::Conflict {
                            code: "stale_lease",
                            message: "Report leaseId is invalid or expired".to_string(),
                        });
                    }
                    return Err(DbError::NotFound {
                        code: "qa_attempt_not_found",
                        message: "No matching QA attempt".to_string(),
                    });
                };
                check_lease_match_on_conn(
                    tx,
                    &row,
                    parsed.lease_id.as_deref(),
                    parsed.node_id.as_deref(),
                    true,
                )?;
                if parsed.lease_id.is_none() {
                    return Err(DbError::Conflict {
                        code: "lease_required",
                        message: "QA attempt report requires an active lease".to_string(),
                    });
                }
                let (rid, plat, att, state, active_lid, owner_node, _, existing_result_sha) = row;
                if parsed.body_request_id.as_deref().is_some_and(|r| r != rid)
                    || parsed.body_platform.as_deref().is_some_and(|p| p != plat)
                    || parsed.body_attempt.is_some_and(|a| a != att)
                {
                    return Err(DbError::Conflict {
                        code: "report_target_mismatch",
                        message: format!(
                            "Report body target does not match resolved attempt ({rid}, {plat}, {att})"
                        ),
                    });
                }
                if state == "cancelled" {
                    return Err(DbError::Conflict {
                        code: "attempt_cancelled",
                        message: "QA attempt is already cancelled".to_string(),
                    });
                }
                if !matches!(state.as_str(), "running" | "unknown" | "reported") {
                    return Err(DbError::Conflict {
                        code: "invalid_attempt_state",
                        message: format!(
                            "QA attempt must be running or unknown before reporting (current state: {state})"
                        ),
                    });
                }

                let pinned = check_attempt_device(
                    tx,
                    &rid,
                    &plat,
                    att,
                    parsed.node_id.as_deref(),
                    parsed.device_id.as_deref(),
                )?;
                check_evidence_devices(input, &plat, pinned.as_deref())?;
                let (project_id, af_run, card_key, commit_sha, expected_artifacts_json, catalog_ids) =
                    tx.query_row(
                        "SELECT project_id, af_run, card_key, commit_sha, expected_artifacts_json,
                                suite_id, suite_version
                         FROM qa_requests WHERE request_id = ?1 LIMIT 1",
                        [&rid],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, String>(3)?,
                                r.get::<_, String>(4)?,
                                catalog_required_tests(
                                    r.get_ref(5)?.as_str()?,
                                    r.get_ref(6)?.as_str()?,
                                    &plat,
                                ),
                            ))
                        },
                    )?;
                let expected_artifact_sha256 =
                    extract_expected_artifact_for_platform(&expected_artifacts_json, &plat);

                let BindingEvaluation {
                    verdict: final_verdict,
                    code: final_code,
                    reason_code: final_reason_code,
                    normalized_tests,
                    failed_step: final_failed_step,
                    binding_chain,
                } = evaluate_binding_and_verdict(
                    &rid,
                    &plat,
                    att,
                    &commit_sha,
                    expected_artifact_sha256.as_deref(),
                    catalog_ids,
                    &parsed,
                );

                let digest_payload = json!({
                    "requestId": rid,
                    "platform": plat,
                    "attempt": att,
                    "status": final_verdict,
                    "code": final_code,
                    "reasonCode": final_reason_code,
                    "builtCommitSha": parsed.built_commit_sha,
                    "checkoutSha": parsed.checkout_sha,
                    "artifactSha256": parsed.artifact_sha256,
                    "installedSha256": parsed.installed_sha256,
                    "appQaRunId": parsed.app_qa_run_id,
                    "requiredTestIds": parsed.required_test_ids,
                    "tests": normalized_tests,
                    "failedStep": final_failed_step,
                });
                let computed_result_sha = parsed
                    .result_sha256
                    .clone()
                    .unwrap_or_else(|| sha256_lower_hex(digest_payload.to_string().as_bytes()));

                if let Some(prev_sha) = existing_result_sha.as_deref() {
                    if prev_sha == computed_result_sha {
                        if let Some(nid) = owner_node.as_deref() {
                            touch_node_on_conn(tx, nid, &now, mono)?;
                        }
                        return Ok((rid, plat, att));
                    }
                    return Err(DbError::Conflict {
                        code: "result_conflict",
                        message: "QA attempt result already recorded with a different digest"
                            .to_string(),
                    });
                }

                let req_tests_json = parsed
                    .required_test_ids
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                let tests_json = if parsed.tests.is_some() {
                    Some(serde_json::to_string(&normalized_tests)?)
                } else {
                    None
                };
                let binding_chain_json = binding_chain
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                let has_verdict_to_store =
                    parsed.verdict_raw.is_some() || has_evidence_metadata || binding_chain.is_some();
                let stored_result_sha = if has_verdict_to_store {
                    Some(computed_result_sha)
                } else {
                    None
                };

                tx.execute(
                    "UPDATE qa_attempts
                     SET state = 'reported',
                         verdict = COALESCE(?1, verdict),
                         code = COALESCE(?2, code),
                         reason_code = ?3,
                         built_commit_sha = COALESCE(?4, built_commit_sha),
                         checkout_sha = COALESCE(?5, checkout_sha),
                         artifact_sha256 = COALESCE(?6, artifact_sha256),
                         installed_sha256 = COALESCE(?7, installed_sha256),
                         app_qa_run_id = COALESCE(?8, app_qa_run_id),
                         device_id = ?9,
                         device_name = COALESCE(?10, device_name),
                         os_version = COALESCE(?11, os_version),
                         required_test_ids_json = COALESCE(?12, required_test_ids_json),
                         tests_json = COALESCE(?13, tests_json),
                         failed_step = COALESCE(?14, failed_step),
                         result_sha256 = COALESCE(?15, result_sha256),
                         binding_chain_json = COALESCE(?16, binding_chain_json),
                         lease_id = NULL,
                         lease_expires_mono_ms = NULL,
                         updated_at = ?17
                     WHERE request_id = ?18 AND platform = ?19 AND attempt = ?20",
                    params![
                        if has_verdict_to_store {
                            Some(final_verdict.as_str())
                        } else {
                            None
                        },
                        final_code,
                        final_reason_code,
                        parsed.built_commit_sha,
                        parsed.checkout_sha,
                        parsed.artifact_sha256,
                        parsed.installed_sha256,
                        parsed.app_qa_run_id,
                        parsed.device_id,
                        parsed.device_name,
                        parsed.os_version,
                        req_tests_json,
                        tests_json,
                        final_failed_step,
                        stored_result_sha,
                        binding_chain_json,
                        now,
                        rid,
                        plat,
                        att,
                    ],
                )?;
                if let Some(lid) = active_lid.as_deref() {
                    tx.execute(
                        "UPDATE qa_job_leases SET state = 'completed', released_at = ?1 WHERE lease_id = ?2",
                        params![now, lid],
                    )?;
                }
                if let Some(nid) = owner_node.as_deref() {
                    touch_node_on_conn(tx, nid, &now, mono)?;
                }
                if matches!(final_verdict.as_str(), "FAIL" | "BLOCKED" | "unknown") {
                    append_event_on_conn(
                        tx,
                        None,
                        "qa.result",
                        &json!({
                            "requestId": rid,
                            "projectId": project_id,
                            "afRun": af_run,
                            "cardKey": card_key,
                            "platform": plat,
                            "attempt": att,
                            "status": final_verdict,
                            "code": final_code,
                            "reasonCode": final_reason_code,
                            "failedStep": final_failed_step,
                            "isAfRunDone": false,
                        }),
                    )?;
                }
                Ok((rid, plat, att))
            })?;
            get_qa_attempt_on_conn(conn, &rid, &plat, att)
        })
    }

    pub fn revoke_qa_node_by_session_id(&self, session_id: &str) -> Result<usize, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE qa_nodes SET state = 'revoked', updated_at = ?1
                     WHERE session_id = ?2 AND state != 'revoked'",
                    params![now, session_id],
                )?;
                Ok(updated)
            })
        })
    }

    pub fn revoke_all_qa_nodes(&self) -> Result<usize, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE qa_nodes SET state = 'revoked', updated_at = ?1
                     WHERE state != 'revoked'",
                    params![now],
                )?;
                Ok(updated)
            })
        })
    }

    pub fn verify_qa_node_session_active(
        &self,
        node_id: &str,
        session_id: &str,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT node_id, state FROM qa_nodes WHERE session_id = ?1 LIMIT 1",
                    [session_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((found_nid, state)) = row else {
                return Err(DbError::Forbidden {
                    code: "qa_node_unauthorized",
                    message: "QA node session is not registered".to_string(),
                });
            };
            if found_nid != node_id {
                return Err(DbError::Forbidden {
                    code: "qa_node_identity_mismatch",
                    message: "QA nodeId does not match authenticated session".to_string(),
                });
            }
            if state != "active" {
                return Err(DbError::Forbidden {
                    code: "qa_node_revoked",
                    message: "QA node is revoked".to_string(),
                });
            }
            Ok(())
        })
    }

    pub fn verify_qa_node_owns_attempt(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        node_id: &str,
        session_id: &str,
    ) -> Result<(), DbError> {
        validate_qa_platform(platform)?;
        validate_qa_attempt_number(attempt)?;
        self.with_conn(|conn| {
            let _ = resolve_active_node_on_conn(conn, Some(node_id), Some(session_id))?;
            let owner_on_attempt: Option<Option<String>> = conn
                .query_row(
                    "SELECT leased_by_node_id FROM qa_attempts
                     WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 LIMIT 1",
                    params![request_id, platform, attempt],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(leased_by) = owner_on_attempt else {
                return Err(DbError::NotFound {
                    code: "qa_attempt_not_found",
                    message: "No matching QA attempt".to_string(),
                });
            };
            if leased_by.as_deref() == Some(node_id) {
                return Ok(());
            }
            let leased_ever: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM qa_job_leases
                     WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 AND node_id = ?4 LIMIT 1",
                    params![request_id, platform, attempt, node_id],
                    |r| r.get(0),
                )
                .optional()?;
            if leased_ever.is_some() {
                return Ok(());
            }
            Err(DbError::Forbidden {
                code: "lease_owner_mismatch",
                message: "QA attempt is not owned by this QA node".to_string(),
            })
        })
    }

    pub fn get_qa_artifact_meta(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        artifact_id: &str,
    ) -> Result<Option<(String, String, i64)>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT relative_path, sha256, bytes FROM qa_artifacts
                 WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 AND artifact_id = ?4 LIMIT 1",
                params![request_id, platform, attempt, artifact_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn qa_artifact_bytes_totals(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
    ) -> Result<(u64, u64), DbError> {
        self.with_conn(|conn| {
            let job_bytes: i64 = conn.query_row(
                "SELECT COALESCE(SUM(bytes), 0) FROM qa_artifacts
                 WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3",
                params![request_id, platform, attempt],
                |r| r.get(0),
            )?;
            let total_bytes: i64 = conn.query_row(
                "SELECT COALESCE(SUM(bytes), 0) FROM qa_artifacts",
                [],
                |r| r.get(0),
            )?;
            Ok((
                u64::try_from(job_bytes).unwrap_or(0),
                u64::try_from(total_bytes).unwrap_or(0),
            ))
        })
    }

    pub fn record_qa_artifact_idempotent(
        &self,
        input: crate::write::QaArtifactInput<'_>,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let rid = input.request_id.to_string();
        let plat = input.platform.to_string();
        let aid = input.artifact_id.to_string();
        let rel = input.rel_path.to_string();
        let sha = input.sha256.to_ascii_lowercase();
        let attempt = input.attempt;
        let bytes = input.bytes;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String, i64)> = tx
                    .query_row(
                        "SELECT relative_path, sha256, bytes FROM qa_artifacts
                         WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 AND artifact_id = ?4
                         LIMIT 1",
                        params![rid, plat, attempt, aid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                if let Some((prev_rel, prev_sha, prev_bytes)) = existing {
                    if prev_sha.eq_ignore_ascii_case(&sha) && prev_bytes == bytes {
                        return Ok(json!({
                            "requestId": rid,
                            "platform": plat,
                            "attempt": attempt,
                            "artifactId": aid,
                            "relativePath": prev_rel,
                            "sha256": prev_sha.to_ascii_lowercase(),
                            "bytes": prev_bytes,
                            "idempotent": true,
                        }));
                    }
                    return Err(DbError::Conflict {
                        code: "artifact_conflict",
                        message: "QA artifact already exists with a different digest".to_string(),
                    });
                }
                let by_rel: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT sha256, bytes FROM qa_artifacts
                         WHERE request_id = ?1 AND relative_path = ?2 LIMIT 1",
                        params![rid, rel],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((prev_sha, prev_bytes)) = by_rel {
                    if prev_sha.eq_ignore_ascii_case(&sha) && prev_bytes == bytes {
                        return Ok(json!({
                            "requestId": rid,
                            "platform": plat,
                            "attempt": attempt,
                            "artifactId": aid,
                            "relativePath": rel,
                            "sha256": prev_sha.to_ascii_lowercase(),
                            "bytes": prev_bytes,
                            "idempotent": true,
                        }));
                    }
                    return Err(DbError::Conflict {
                        code: "artifact_conflict",
                        message: "QA artifact path already exists with a different digest"
                            .to_string(),
                    });
                }
                tx.execute(
                    "INSERT INTO qa_artifacts (
                        request_id, platform, attempt, artifact_id, kind, relative_path, sha256, bytes, created_at
                    ) VALUES (?1, ?2, ?3, ?4, 'evidence', ?5, ?6, ?7, ?8)",
                    params![rid, plat, attempt, aid, rel, sha, bytes, now],
                )?;
                Ok(json!({
                    "requestId": rid,
                    "platform": plat,
                    "attempt": attempt,
                    "artifactId": aid,
                    "relativePath": rel,
                    "sha256": sha,
                    "bytes": bytes,
                }))
            })
        })
    }
}
