use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::DbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedQaQueryStats {
    pub attempts_queries: usize,
    pub artifacts_queries: usize,
}

pub const QA_ATTEMPT_COLS: &str =
    "request_id, platform, attempt, cause, state, verdict, code, lease_id,
    leased_by_node_id, stop_requested_at, built_commit_sha, artifact_sha256,
    installed_sha256, app_qa_run_id, device_id, device_name, os_version,
    required_test_ids_json, tests_json, result_sha256, failed_step, created_at, updated_at,
    reason_code, checkout_sha, binding_chain_json";

pub fn is_valid_qa_commit_sha(raw: &str) -> bool {
    let trimmed = raw.trim();
    (7..=64).contains(&trimmed.len())
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && !trimmed.bytes().all(|b| b == b'0')
}

pub fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn validate_qa_platform(platform: &str) -> Result<(), DbError> {
    if !matches!(platform, "android" | "ios") {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "Platform must be android or ios".to_string(),
        });
    }
    Ok(())
}

pub fn validate_qa_attempt_number(attempt: i64) -> Result<(), DbError> {
    if attempt < 1 {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "Attempt must be >= 1".to_string(),
        });
    }
    Ok(())
}

pub fn normalize_qa_verdict(raw: &str) -> Result<&'static str, DbError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pass" => Ok("PASS"),
        "fail" => Ok("FAIL"),
        "blocked" => Ok("BLOCKED"),
        "unknown" => Ok("unknown"),
        _ => Err(DbError::InvalidInput {
            code: "invalid_verdict",
            message: format!("Invalid QA verdict: {raw}"),
        }),
    }
}

fn parse_json_array_or_empty(raw: Option<&str>) -> Value {
    raw.and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]))
}

pub fn load_qa_artifacts_grouped(
    conn: &Connection,
    request_id: &str,
    target: Option<(&str, i64)>,
) -> Result<HashMap<(String, i64), Vec<Value>>, DbError> {
    let mut grouped: HashMap<(String, i64), Vec<Value>> = HashMap::new();
    let map_row = |r: &Row<'_>| -> rusqlite::Result<((String, i64), Value)> {
        let plat = r.get::<_, String>(0)?;
        let att = r.get::<_, i64>(1)?;
        let val = json!({
            "artifactId": r.get::<_, String>(2)?,
            "kind": r.get::<_, String>(3)?,
            "relPath": r.get::<_, String>(4)?,
            "sha256": r.get::<_, String>(5)?,
            "bytes": r.get::<_, i64>(6)?,
        });
        Ok(((plat, att), val))
    };
    let (plat_filter, att_filter) = match target {
        Some((plat, att)) => (Some(plat), Some(att)),
        None => (None, None),
    };
    let mut stmt = conn.prepare(
        "SELECT platform, attempt, artifact_id, kind, relative_path, sha256, bytes
         FROM qa_artifacts
         WHERE request_id = ?1
           AND (?2 IS NULL OR platform = ?2)
           AND (?3 IS NULL OR attempt = ?3)
         ORDER BY created_at ASC",
    )?;
    for row in stmt.query_map(params![request_id, plat_filter, att_filter], map_row)? {
        let (key, artifact) = row?;
        grouped.entry(key).or_default().push(artifact);
    }
    Ok(grouped)
}

pub fn row_to_qa_attempt_json(
    r: &Row<'_>,
    request_commit_sha: &str,
    artifacts: Vec<Value>,
) -> rusqlite::Result<Value> {
    let verdict = r.get::<_, Option<String>>(5)?;
    let code = r.get::<_, Option<String>>(6)?;
    let built_commit_sha = r.get::<_, Option<String>>(10)?;
    let artifact_sha256 = r.get::<_, Option<String>>(11)?;
    let installed_sha256 = r.get::<_, Option<String>>(12)?;
    let app_qa_run_id = r.get::<_, Option<String>>(13)?;
    let device_id = r.get::<_, Option<String>>(14)?;
    let device_name = r.get::<_, Option<String>>(15)?;
    let os_version = r.get::<_, Option<String>>(16)?;
    let required_test_ids_json = r.get::<_, Option<String>>(17)?;
    let tests_json = r.get::<_, Option<String>>(18)?;
    let result_sha256 = r.get::<_, Option<String>>(19)?;
    let failed_step = r.get::<_, Option<String>>(20)?;
    let reason_code = r.get::<_, Option<String>>(23)?;
    let checkout_sha = r.get::<_, Option<String>>(24)?;
    let binding_chain_raw = r.get::<_, Option<String>>(25)?;
    let binding_chain: Option<Value> = binding_chain_raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());

    let result = verdict.as_ref().map(|status| {
        json!({
            "status": status,
            "code": code,
            "reasonCode": reason_code,
            "builtCommitSha": built_commit_sha.as_deref().unwrap_or(request_commit_sha),
            "checkoutSha": checkout_sha,
            "artifactSha256": artifact_sha256,
            "installedSha256": installed_sha256,
            "appQaRunId": app_qa_run_id,
            "deviceId": device_id,
            "deviceName": device_name,
            "osVersion": os_version,
            "requiredTestIds": parse_json_array_or_empty(required_test_ids_json.as_deref()),
            "tests": parse_json_array_or_empty(tests_json.as_deref()),
            "failedStep": failed_step,
            "resultSha256": result_sha256.as_deref().unwrap_or(""),
            "bindingChain": binding_chain,
            "isAfRunDone": false,
        })
    });

    Ok(json!({
        "requestId": r.get::<_, String>(0)?,
        "platform": r.get::<_, String>(1)?,
        "attempt": r.get::<_, i64>(2)?,
        "cause": r.get::<_, String>(3)?,
        "state": r.get::<_, String>(4)?,
        "cancelRequestedAt": r.get::<_, Option<String>>(9)?,
        "verdict": verdict,
        "code": code,
        "reasonCode": reason_code,
        "bindingChain": binding_chain,
        "leaseId": r.get::<_, Option<String>>(7)?,
        "leasedByNodeId": r.get::<_, Option<String>>(8)?,
        "failedStep": failed_step,
        "result": result,
        "artifacts": artifacts,
        "isAfRunDone": false,
        "createdAt": r.get::<_, String>(21)?,
        "updatedAt": r.get::<_, String>(22)?,
    }))
}

pub fn get_qa_attempt_on_conn(
    conn: &Connection,
    request_id: &str,
    platform: &str,
    attempt: i64,
) -> Result<Value, DbError> {
    let commit_sha: String = conn
        .query_row(
            "SELECT commit_sha FROM qa_requests WHERE request_id = ?1 LIMIT 1",
            [request_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "qa_request_not_found",
            message: format!("No QA request {request_id}"),
        })?;
    let mut artifacts_by_attempt =
        load_qa_artifacts_grouped(conn, request_id, Some((platform, attempt)))?;
    let artifacts = artifacts_by_attempt
        .remove(&(platform.to_string(), attempt))
        .unwrap_or_default();
    let sql = format!(
        "SELECT {QA_ATTEMPT_COLS} FROM qa_attempts WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 LIMIT 1"
    );
    conn.query_row(&sql, params![request_id, platform, attempt], |r| {
        row_to_qa_attempt_json(r, &commit_sha, artifacts)
    })
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "qa_attempt_not_found",
        message: "No matching QA attempt".to_string(),
    })
}
