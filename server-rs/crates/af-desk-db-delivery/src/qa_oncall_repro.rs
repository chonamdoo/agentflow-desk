use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::qa_nodes_leases::{now_mono_ms, parse_string_vec, sweep_expired_qa_leases_on_conn};
use af_desk_db_core::DbError;
use af_desk_db_core::{
    append_event_on_conn, is_valid_qa_commit_sha, now_iso, sha256_lower_hex, validate_qa_platform,
    with_write_tx,
};

pub const ONCALL_REPRO_QA_KIND: &str = "oncall_repro";
pub const ONCALL_REPRO_SUITE_ID: &str = "oncall-repro";
pub const ONCALL_REPRO_NOT_REPRODUCED_CODE: &str = "repro_not_reproduced";
pub const ONCALL_REPRO_AF_RUN_PREFIX: &str = "oncall-repro:";

#[derive(Debug, Clone)]
pub struct OncallReproDispatch {
    pub plan_id: String,
    pub project_id: String,
    pub platform: String,
    pub commit_sha: String,
    pub suite_version: String,
    pub target_node_id: String,
    pub approved_by: String,
    pub approved_by_kind: String,
    pub force_reassign: bool,
}

pub fn oncall_repro_af_run_key(plan_id: &str) -> String {
    format!("{ONCALL_REPRO_AF_RUN_PREFIX}{plan_id}")
}

pub fn oncall_repro_outcome(
    attempt_state: &str,
    verdict: Option<&str>,
    code: Option<&str>,
) -> Option<&'static str> {
    match (attempt_state, verdict) {
        ("reported", Some("FAIL")) => Some("reproduced"),
        ("reported", Some("BLOCKED")) if code == Some(ONCALL_REPRO_NOT_REPRODUCED_CODE) => {
            Some("not_reproduced")
        }
        ("reported", Some("BLOCKED" | "PASS")) => Some("failed"),
        ("reported" | "unknown", Some("unknown")) | ("unknown", _) => Some("timed_out"),
        _ => None,
    }
}

fn is_completed_outcome(outcome: Option<&str>) -> bool {
    matches!(outcome, Some("reproduced" | "not_reproduced"))
}

struct LatestAttempt {
    attempt: i64,
    state: String,
    verdict: Option<String>,
    code: Option<String>,
    lease_id: Option<String>,
}

fn load_latest_attempt(
    conn: &Connection,
    request_id: &str,
    platform: &str,
) -> Result<Option<LatestAttempt>, DbError> {
    conn.query_row(
        "SELECT attempt, state, verdict, code, lease_id FROM qa_attempts
         WHERE request_id = ?1 AND platform = ?2
         ORDER BY attempt DESC LIMIT 1",
        params![request_id, platform],
        |r| {
            Ok(LatestAttempt {
                attempt: r.get(0)?,
                state: r.get(1)?,
                verdict: r.get(2)?,
                code: r.get(3)?,
                lease_id: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn verify_target_node(
    conn: &Connection,
    node_id: &str,
    platform: &str,
    project_id: &str,
) -> Result<(), DbError> {
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT state, platforms_json, project_ids_json FROM qa_nodes WHERE node_id = ?1 LIMIT 1",
            [node_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((state, plats_raw, projs_raw)) = row else {
        return Err(DbError::Forbidden {
            code: "qa_node_unauthorized",
            message: "Target QA node is not registered".to_string(),
        });
    };
    if state != "active" {
        return Err(DbError::Forbidden {
            code: "qa_node_revoked",
            message: "Target QA node is revoked".to_string(),
        });
    }
    let scoped = |raw: &str, wanted: &str| {
        serde_json::from_str::<Vec<String>>(raw)
            .is_ok_and(|list| list.iter().any(|item| item == wanted))
    };
    if !scoped(&plats_raw, platform) {
        return Err(DbError::Forbidden {
            code: "qa_node_scope_mismatch",
            message: "Target QA node is not authorized for this platform".to_string(),
        });
    }
    if !scoped(&projs_raw, project_id) {
        return Err(DbError::Forbidden {
            code: "qa_node_scope_mismatch",
            message: "Target QA node is not authorized for this project".to_string(),
        });
    }
    Ok(())
}

fn release_active_lease(
    conn: &Connection,
    lease_id: Option<&str>,
    now: &str,
) -> Result<(), DbError> {
    if let Some(lid) = lease_id {
        conn.execute(
            "UPDATE qa_job_leases SET state = 'released', released_at = ?1
             WHERE lease_id = ?2 AND state = 'active'",
            params![now, lid],
        )?;
    }
    Ok(())
}

fn cancel_pre_start_attempt(
    conn: &Connection,
    request_id: &str,
    platform: &str,
    latest: &LatestAttempt,
    now: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE qa_attempts
         SET state = 'cancelled',
             stop_requested_at = COALESCE(stop_requested_at, ?1),
             device_id = NULL,
             lease_id = NULL,
             leased_by_node_id = NULL,
             lease_granted_at = NULL,
             lease_expires_mono_ms = NULL,
             updated_at = ?1
         WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4 AND state IN ('queued', 'leased')",
        params![now, request_id, platform, latest.attempt],
    )?;
    release_active_lease(conn, latest.lease_id.as_deref(), now)
}

fn insert_oncall_request(
    tx: &Connection,
    request_id: &str,
    af_run: &str,
    dispatch: &OncallReproDispatch,
    now: &str,
) -> Result<(), DbError> {
    let platforms = vec![dispatch.platform.clone()];
    let platforms_json = serde_json::to_string(&platforms)?;
    let payload_canonical = json!({
        "kind": ONCALL_REPRO_QA_KIND,
        "projectId": dispatch.project_id,
        "afRun": af_run,
        "commitSha": dispatch.commit_sha,
        "suiteId": ONCALL_REPRO_SUITE_ID,
        "suiteVersion": dispatch.suite_version,
        "requiredPlatforms": platforms,
    });
    let payload_sha = sha256_lower_hex(serde_json::to_string(&payload_canonical)?.as_bytes());
    tx.execute(
        "INSERT INTO qa_requests (
            request_id, project_id, af_run, card_key, commit_sha, suite_id,
            suite_version, required_platforms_json, payload_sha256, state,
            requested_by, approved_by, approved_by_kind, approved_at, participants_json,
            expected_artifacts_json, kind, target_node_id, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'approved', ?10, ?10, ?11, ?12, '[]', '{}', ?13, ?14, ?12, ?12)",
        params![
            request_id,
            dispatch.project_id,
            af_run,
            dispatch.plan_id,
            dispatch.commit_sha,
            ONCALL_REPRO_SUITE_ID,
            dispatch.suite_version,
            platforms_json,
            payload_sha,
            dispatch.approved_by,
            dispatch.approved_by_kind,
            now,
            ONCALL_REPRO_QA_KIND,
            dispatch.target_node_id,
        ],
    )?;
    tx.execute(
        "INSERT INTO qa_attempts (
            request_id, platform, attempt, cause, state, created_at, updated_at
        ) VALUES (?1, ?2, 1, 'initial', 'queued', ?3, ?3)",
        params![request_id, dispatch.platform, now],
    )?;
    Ok(())
}

fn binding_on_conn(conn: &Connection, af_run: &str) -> Result<Option<Value>, DbError> {
    type RequestRow = (
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        String,
    );
    let req: Option<RequestRow> = conn
        .query_row(
            "SELECT request_id, project_id, commit_sha, required_platforms_json, state,
                    target_node_id, updated_at
             FROM qa_requests WHERE kind = 'oncall_repro' AND af_run = ?1 LIMIT 1",
            [af_run],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .optional()?;
    let Some((request_id, project_id, commit_sha, plats_raw, req_state, target_node, req_updated)) =
        req
    else {
        return Ok(None);
    };
    let platform = parse_string_vec(Some(&plats_raw))
        .into_iter()
        .next()
        .unwrap_or_default();
    type AttemptRow = (
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
    );
    let attempt: Option<AttemptRow> = conn
        .query_row(
            "SELECT attempt, state, verdict, code, reason_code, lease_id, leased_by_node_id,
                    device_id, stop_requested_at, updated_at
             FROM qa_attempts WHERE request_id = ?1 AND platform = ?2
             ORDER BY attempt DESC LIMIT 1",
            params![request_id, platform],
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
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )
        .optional()?;
    let mut out = json!({
        "requestId": request_id,
        "projectId": project_id,
        "platform": platform,
        "commitSha": commit_sha,
        "requestState": req_state,
        "targetNodeId": target_node,
        "generation": 0,
        "isAfRunDone": false,
        "updatedAt": req_updated,
    });
    let Some((
        att,
        state,
        verdict,
        code,
        reason_code,
        lease_id,
        leased_by,
        device_id,
        stop_requested_at,
        att_updated,
    )) = attempt
    else {
        return Ok(Some(out));
    };
    let last_lease: Option<(String, String, String)> = conn
        .query_row(
            "SELECT lease_id, node_id, state FROM qa_job_leases
             WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3
             ORDER BY granted_at DESC, rowid DESC LIMIT 1",
            params![request_id, platform, att],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let outcome = oncall_repro_outcome(&state, verdict.as_deref(), code.as_deref());
    if let Some(map) = out.as_object_mut() {
        map.insert("generation".to_string(), json!(att));
        map.insert("attemptState".to_string(), json!(state));
        map.insert("verdict".to_string(), json!(verdict));
        map.insert("code".to_string(), json!(code));
        map.insert("reasonCode".to_string(), json!(reason_code));
        map.insert(
            "leaseId".to_string(),
            json!(
                lease_id
                    .clone()
                    .or_else(|| last_lease.as_ref().map(|l| l.0.clone()))
            ),
        );
        map.insert(
            "nodeId".to_string(),
            json!(leased_by.or_else(|| last_lease.as_ref().map(|l| l.1.clone()))),
        );
        map.insert(
            "leaseState".to_string(),
            json!(last_lease.as_ref().map(|l| l.2.clone())),
        );
        map.insert("deviceId".to_string(), json!(device_id));
        map.insert(
            "cancelRequested".to_string(),
            json!(stop_requested_at.is_some()),
        );
        map.insert(
            "executionId".to_string(),
            json!(format!("dq-{request_id}-{platform}-{att}")),
        );
        map.insert("outcome".to_string(), json!(outcome));
        map.insert("updatedAt".to_string(), json!(att_updated));
    }
    Ok(Some(out))
}

impl crate::DeliveryDb<'_> {
    pub fn dispatch_oncall_repro_attempt(
        &self,
        dispatch: &OncallReproDispatch,
    ) -> Result<Value, DbError> {
        validate_qa_platform(&dispatch.platform)?;
        if !is_valid_qa_commit_sha(&dispatch.commit_sha) {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "commitSha must be a 7-64 char non-zero hex git commit SHA".to_string(),
            });
        }
        if !matches!(
            dispatch.approved_by_kind.as_str(),
            "desktop_owner" | "ssh_attach"
        ) {
            return Err(DbError::Forbidden {
                code: "owner_approval_required",
                message: "Only a desktop owner or ssh-attach session may dispatch repro runs"
                    .to_string(),
            });
        }
        let af_run = oncall_repro_af_run_key(&dispatch.plan_id);
        let commit_sha = dispatch.commit_sha.to_ascii_lowercase();
        let dispatch = OncallReproDispatch {
            commit_sha,
            ..dispatch.clone()
        };
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            with_write_tx(conn, |tx| {
                let now = now_iso();
                let verify_node = || {
                    verify_target_node(
                        tx,
                        &dispatch.target_node_id,
                        &dispatch.platform,
                        &dispatch.project_id,
                    )
                };
                let existing: Option<(String, String, String, String)> = tx
                    .query_row(
                        "SELECT request_id, state, required_platforms_json, project_id FROM qa_requests
                         WHERE kind = 'oncall_repro' AND af_run = ?1 LIMIT 1",
                        [&af_run],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((request_id, req_state, plats_raw, stored_project)) = existing else {
                    verify_node()?;
                    let request_id = format!("oncall-{}", dispatch.plan_id);
                    let taken: Option<i64> = tx
                        .query_row(
                            "SELECT 1 FROM qa_requests WHERE request_id = ?1 LIMIT 1",
                            [&request_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if taken.is_some() {
                        return Err(DbError::Conflict {
                            code: "qa_request_id_conflict",
                            message: "Another QA request already uses this repro request id"
                                .to_string(),
                        });
                    }
                    insert_oncall_request(tx, &request_id, &af_run, &dispatch, &now)?;
                    append_event_on_conn(
                        tx,
                        None,
                        "qa.attempt.queued",
                        &json!({
                            "requestId": request_id,
                            "platform": dispatch.platform,
                            "attempt": 1,
                            "kind": ONCALL_REPRO_QA_KIND,
                            "targetNodeId": dispatch.target_node_id,
                            "isAfRunDone": false,
                        }),
                    )?;
                    return Ok(());
                };
                if req_state != "approved" {
                    return Err(DbError::Conflict {
                        code: "qa_request_not_active",
                        message: "Repro QA request is closed".to_string(),
                    });
                }
                if stored_project != dispatch.project_id {
                    return Err(DbError::Conflict {
                        code: "repro_project_mismatch",
                        message: "projectId does not match the project pinned at first dispatch"
                            .to_string(),
                    });
                }
                if !parse_string_vec(Some(&plats_raw))
                    .iter()
                    .any(|p| p == &dispatch.platform)
                {
                    return Err(DbError::Conflict {
                        code: "repro_platform_mismatch",
                        message: "Repro platform does not match the existing QA request"
                            .to_string(),
                    });
                }
                verify_node()?;
                let latest = load_latest_attempt(tx, &request_id, &dispatch.platform)?;
                if let Some(latest) = latest.as_ref() {
                    let outcome = oncall_repro_outcome(
                        &latest.state,
                        latest.verdict.as_deref(),
                        latest.code.as_deref(),
                    );
                    if is_completed_outcome(outcome) {
                        return Err(DbError::Conflict {
                            code: "repro_already_completed",
                            message: "Completed repro plan cannot claim a new execution lease"
                                .to_string(),
                        });
                    }
                    match latest.state.as_str() {
                        "queued" | "leased" if dispatch.force_reassign => {
                            cancel_pre_start_attempt(
                                tx,
                                &request_id,
                                &dispatch.platform,
                                latest,
                                &now,
                            )?;
                        }
                        "queued" | "leased" | "running" => {
                            return Err(DbError::Conflict {
                                code: "lease_already_active",
                                message:
                                    "An active QA attempt already exists for this repro plan"
                                        .to_string(),
                            });
                        }
                        _ => {}
                    }
                }
                let next: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(attempt), 0) + 1 FROM qa_attempts
                     WHERE request_id = ?1 AND platform = ?2",
                    params![request_id, dispatch.platform],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO qa_attempts (
                        request_id, platform, attempt, cause, state, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, 'human_rerun', 'queued', ?4, ?4)",
                    params![request_id, dispatch.platform, next, now],
                )?;
                tx.execute(
                    "UPDATE qa_requests SET target_node_id = ?1, updated_at = ?2 WHERE request_id = ?3",
                    params![dispatch.target_node_id, now, request_id],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "qa.attempt.rerun",
                    &json!({
                        "requestId": request_id,
                        "platform": dispatch.platform,
                        "attempt": next,
                        "kind": ONCALL_REPRO_QA_KIND,
                        "targetNodeId": dispatch.target_node_id,
                    }),
                )?;
                Ok(())
            })?;
            binding_on_conn(conn, &af_run)?.ok_or_else(|| DbError::NotFound {
                code: "qa_request_not_found",
                message: "Repro QA request was not created".to_string(),
            })
        })
    }

    pub fn oncall_repro_bindings(&self) -> Result<HashMap<String, Value>, DbError> {
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let mut stmt = conn.prepare(
                "SELECT af_run FROM qa_requests WHERE kind = 'oncall_repro' ORDER BY created_at ASC",
            )?;
            let keys = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            let mut out = HashMap::new();
            for key in keys {
                let Some(plan_id) = key.strip_prefix("oncall-repro:") else {
                    continue;
                };
                if let Some(binding) = binding_on_conn(conn, &key)? {
                    out.insert(plan_id.to_string(), binding);
                }
            }
            Ok(out)
        })
    }

    pub fn close_oncall_repro_request(&self, plan_id: &str) -> Result<Option<Value>, DbError> {
        let af_run = oncall_repro_af_run_key(plan_id);
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let found = with_write_tx(conn, |tx| {
                let now = now_iso();
                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT request_id, required_platforms_json FROM qa_requests
                         WHERE kind = 'oncall_repro' AND af_run = ?1 LIMIT 1",
                        [&af_run],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((request_id, plats_raw)) = existing else {
                    return Ok(false);
                };
                for platform in parse_string_vec(Some(&plats_raw)) {
                    let mut stmt = tx.prepare(
                        "SELECT attempt, state, verdict, code, lease_id FROM qa_attempts
                         WHERE request_id = ?1 AND platform = ?2 AND state IN ('queued', 'leased', 'running')",
                    )?;
                    let open = stmt
                        .query_map(params![request_id, platform], |r| {
                            Ok(LatestAttempt {
                                attempt: r.get(0)?,
                                state: r.get(1)?,
                                verdict: r.get(2)?,
                                code: r.get(3)?,
                                lease_id: r.get(4)?,
                            })
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    drop(stmt);
                    for att in open {
                        if matches!(att.state.as_str(), "queued" | "leased") {
                            cancel_pre_start_attempt(tx, &request_id, &platform, &att, &now)?;
                        } else {
                            tx.execute(
                                "UPDATE qa_attempts
                                 SET stop_requested_at = ?1, updated_at = ?1
                                 WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4
                                   AND stop_requested_at IS NULL",
                                params![now, request_id, platform, att.attempt],
                            )?;
                            release_active_lease(tx, att.lease_id.as_deref(), &now)?;
                        }
                    }
                }
                tx.execute(
                    "UPDATE qa_requests SET state = 'closed', updated_at = ?1
                     WHERE request_id = ?2 AND state != 'closed'",
                    params![now, request_id],
                )?;
                Ok(true)
            })?;
            if !found {
                return Ok(None);
            }
            binding_on_conn(conn, &af_run)
        })
    }
}
