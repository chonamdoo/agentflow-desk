use std::collections::HashSet;

use af_desk_db::{DbError, DeskDb, PmWorkTask};
use af_skill_bundle::lock::is_lower_hex;
use serde_json::{Map, Value, json};

use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::orchestration::pm_work_view::WorkSnapshot;
use crate::routes_batch3::Batch3Context;
use crate::skill_mcp::{
    is_valid_skill_mcp_name, validate_catalog_source, validate_catalog_version,
};

const COUNT_KEYS: [&str; 14] = [
    "listAllowedCount",
    "listDeniedCount",
    "bodyReadAllowedCount",
    "bodyReadDeniedCount",
    "bodyDeliveredAllowedCount",
    "bodyDeliveredDeniedCount",
    "refReadAllowedCount",
    "refReadDeniedCount",
    "refDeliveredAllowedCount",
    "refDeliveredDeniedCount",
    "otherReadDeniedCount",
    "otherDeliveredDeniedCount",
    "unmatchedDeliveryCount",
    "pendingReadCount",
];

pub(super) async fn load_skill_evidence(
    ctx: &Batch3Context<'_>,
    snapshot: &WorkSnapshot,
    task: &PmWorkTask,
    session_visible: bool,
) -> Result<Option<Value>, DbError> {
    if !session_visible || !task.runs_in_session() {
        return Ok(None);
    }
    let parent_session_id = snapshot.session_id.clone();
    let project_id = snapshot.project_id.clone();
    let task_owned = task.clone();
    run_db(ctx.db, move |db| {
        if parent_session_id.is_empty() || project_id.is_empty() {
            return Ok(None);
        }
        let aliases = Registry::aliases(db)?;
        let stored_project_id = aliases.stored_id(&project_id);
        load_from_db_for_stored_project(
            db,
            &parent_session_id,
            stored_project_id,
            &task_owned,
            session_visible,
        )
    })
    .await
}

pub(super) fn load_from_db_for_stored_project(
    db: &DeskDb,
    snapshot_session_id: &str,
    stored_project_id: &str,
    task: &PmWorkTask,
    session_visible: bool,
) -> Result<Option<Value>, DbError> {
    if !session_visible || !task.runs_in_session() {
        return Ok(None);
    }
    if snapshot_session_id.is_empty()
        || stored_project_id.is_empty()
        || task.parent_session_id != snapshot_session_id
        || task.slice.project_id != stored_project_id
    {
        return Ok(None);
    }
    let Some(session_id) = task.session_id.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let Some(turn_id) = task
        .turn
        .as_ref()
        .map(|turn| turn.id.as_str())
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let Some(telemetry) = db.latest_pm_work_skill_telemetry(
        snapshot_session_id,
        stored_project_id,
        &task.slice.slice_id,
        session_id,
        turn_id,
    )?
    else {
        return Ok(None);
    };
    Ok(project_skill_evidence(
        &telemetry,
        task.attempt.saturating_add(1),
        session_id,
        stored_project_id,
        turn_id,
    ))
}

fn project_skill_evidence(
    telemetry: &Value,
    task_attempt: u32,
    expected_session_id: &str,
    expected_project_id: &str,
    expected_turn_id: &str,
) -> Option<Value> {
    if telemetry.get("scope").and_then(Value::as_str) != Some("session")
        || telemetry.get("sessionId").and_then(Value::as_str) != Some(expected_session_id)
        || telemetry.get("projectId").and_then(Value::as_str) != Some(expected_project_id)
        || telemetry.get("turnId").and_then(Value::as_str) != Some(expected_turn_id)
    {
        return None;
    }
    let obs = telemetry.get("skillObservation")?.as_object()?;
    if obs.get("schema").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let attempts = obs.get("attempts")?.as_array()?;
    let selected = select_attempt(attempts)?;
    if obs.get("latestAttemptSeq")?.as_u64()? != selected.get("attemptSeq")?.as_u64()? {
        return None;
    }
    let catalog = selected.get("catalog").and_then(Value::as_object);
    let base_status = match (
        parse_delivery_status(selected.get("catalogStatus")),
        catalog.and_then(|c| parse_delivery_status(c.get("status"))),
    ) {
        (Some("failed"), _) | (_, Some("failed")) => "failed",
        (Some(status), Some(recorded)) if status == recorded => status,
        _ => "unobservable",
    };
    let reason = sanitize_code_value(selected.get("catalogReason")).or_else(|| {
        catalog
            .and_then(|cat| cat.get("reasons"))
            .and_then(Value::as_array)
            .and_then(|reasons| reasons.iter().find_map(|v| sanitize_code_value(Some(v))))
    });
    let provider = selected
        .get("provider")
        .and_then(Value::as_str)
        .filter(|raw| is_safe_provider_id(raw))
        .unwrap_or("unknown");
    let skill_transport = selected
        .get("skillTransport")
        .and_then(Value::as_str)
        .and_then(allow_skill_transport)
        .unwrap_or("unknown");
    let prompt_dispatched = opt_bool(selected, "promptDispatched");
    let snapshot_sha256 = catalog
        .and_then(|cat| cat.get("snapshotSha256"))
        .and_then(Value::as_str)
        .filter(|hex| is_lower_hex(hex, 64))
        .map(ToOwned::to_owned);
    let project_approval_version = catalog
        .and_then(|cat| cat.get("projectApprovalVersion"))
        .and_then(opt_positive_u64);
    let counts = project_counts(catalog);
    let skills = project_skills(selected, catalog, prompt_dispatched);
    let status = if has_failed_or_missing_skill(selected, catalog, &skills) {
        "failed"
    } else {
        base_status
    };
    Some(json!({
        "schema": 1,
        "status": status,
        "reason": reason,
        "attempt": task_attempt,
        "turnId": expected_turn_id,
        "provider": provider,
        "skillTransport": skill_transport,
        "resumed": opt_bool(selected, "resumed"),
        "compacted": opt_bool(selected, "compacted"),
        "promptDispatched": prompt_dispatched,
        "inlineBodiesSent": opt_bool(selected, "inlineBodiesSent"),
        "promptTruncated": opt_bool(selected, "promptTruncated"),
        "catalogAttached": opt_bool(selected, "catalogAttached"),
        "catalogUnobservable": opt_bool(selected, "catalogUnobservable"),
        "eventsTruncated": catalog.is_some_and(|cat| opt_bool(cat, "eventsTruncated")),
        "revoked": catalog.is_some_and(|cat| opt_bool(cat, "revoked")),
        "revokedWithPendingReads": catalog.is_some_and(|cat| opt_bool(cat, "revokedWithPendingReads")),
        "snapshotSha256": snapshot_sha256,
        "projectApprovalVersion": project_approval_version,
        "workerReadConfirmed": false,
        "workerReadStatus": "unobservable",
        "counts": counts,
        "skills": skills,
    }))
}

fn has_failed_or_missing_skill(
    attempt: &Map<String, Value>,
    catalog: Option<&Map<String, Value>>,
    projected: &[Value],
) -> bool {
    let entry_failed = |entry: &Map<String, Value>| {
        parse_delivery_status(entry.get("status")) == Some("failed") || opt_bool(entry, "missing")
    };
    projected
        .iter()
        .filter_map(Value::as_object)
        .any(entry_failed)
        || attempt
            .get("skills")
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().filter_map(Value::as_object).any(entry_failed))
        || catalog
            .and_then(|cat| cat.get("skills"))
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().filter_map(Value::as_object).any(entry_failed))
}

fn select_attempt(attempts: &[Value]) -> Option<&Map<String, Value>> {
    for entry in attempts.iter().rev() {
        let attempt = entry.as_object()?;
        if attempt.get("attemptOutcome")?.as_str()? != "not_launched" {
            return Some(attempt);
        }
    }
    attempts.last()?.as_object()
}

fn project_counts(catalog: Option<&Map<String, Value>>) -> Value {
    let mut out = Map::with_capacity(COUNT_KEYS.len());
    for key in COUNT_KEYS {
        let count = catalog.map_or(0, |cat| opt_u64(cat, key));
        out.insert(key.to_string(), json!(count));
    }
    Value::Object(out)
}

fn project_skills(
    attempt: &Map<String, Value>,
    catalog: Option<&Map<String, Value>>,
    prompt_dispatched: bool,
) -> Vec<Value> {
    let entry_list = attempt.get("skills").and_then(Value::as_array);
    let mut listed = HashSet::new();
    let mut out = Vec::new();
    if let Some(list) = catalog
        .and_then(|cat| cat.get("skills"))
        .and_then(Value::as_array)
    {
        for cat_skill in list.iter().filter_map(Value::as_object) {
            let Some(skill_id) = cat_skill
                .get("skillId")
                .and_then(Value::as_str)
                .filter(|id| is_valid_skill_mcp_name(id))
            else {
                continue;
            };
            listed.insert(skill_id);
            let status = parse_delivery_status(cat_skill.get("status")).unwrap_or("unobservable");
            let body_status =
                parse_delivery_status(cat_skill.get("bodyStatus")).unwrap_or("unobservable");
            let reference_status = parse_delivery_status(cat_skill.get("referenceStatus"));
            let body_delivered = body_status == "delivered";
            let reference_delivered = reference_status == Some("delivered");
            let source = body_delivered
                .then(|| {
                    cat_skill
                        .get("source")
                        .and_then(Value::as_str)
                        .filter(|s| validate_catalog_source(s))
                        .map(ToOwned::to_owned)
                })
                .flatten();
            let version = body_delivered
                .then(|| {
                    cat_skill
                        .get("version")
                        .and_then(Value::as_str)
                        .filter(|v| validate_catalog_version(v))
                        .map(ToOwned::to_owned)
                })
                .flatten();
            let approval_version = body_delivered
                .then(|| cat_skill.get("approvalVersion").and_then(opt_positive_u64))
                .flatten();
            let body_bytes = body_delivered
                .then(|| cat_skill.get("bodyBytes").and_then(Value::as_u64))
                .flatten();
            let body_sha256 = body_delivered
                .then(|| {
                    cat_skill
                        .get("bodySha256")
                        .and_then(Value::as_str)
                        .filter(|h| is_lower_hex(h, 64))
                        .map(ToOwned::to_owned)
                })
                .flatten();
            let reference_bytes = reference_delivered
                .then(|| cat_skill.get("referenceBytes").and_then(Value::as_u64))
                .flatten();
            let reason = cat_skill
                .get("reasons")
                .and_then(Value::as_array)
                .and_then(|reasons| reasons.iter().find_map(|v| sanitize_code_value(Some(v))));
            let host_read = opt_u64(cat_skill, "bodyReadAllowedCount") > 0
                || opt_u64(cat_skill, "refReadAllowedCount") > 0;
            out.push(json!({
                "skillId": skill_id,
                "status": status,
                "bodyStatus": body_status,
                "referenceStatus": reference_status,
                "source": source,
                "version": version,
                "approvalVersion": approval_version,
                "bodyBytes": body_bytes,
                "bodySha256": body_sha256,
                "referenceBytes": reference_bytes,
                "reason": reason,
                "deliveryChannel": "mcp",
                "hostRead": host_read,
                "bodyDeliveredToWorker": body_delivered,
                "workerReadConfirmed": false,
                "workerReadStatus": "unobservable",
                "missing": false,
                "truncated": opt_bool(cat_skill, "truncated"),
                "unobservable": opt_bool(cat_skill, "unobservable"),
            }));
        }
    }

    if let Some(list) = entry_list {
        for entry in list.iter().filter_map(Value::as_object) {
            let Some(skill_id) = entry
                .get("slug")
                .and_then(Value::as_str)
                .filter(|id| is_valid_skill_mcp_name(id))
            else {
                continue;
            };
            let failed = entry.get("status").and_then(Value::as_str) == Some("failed");
            let status = if failed { "failed" } else { "unobservable" };
            let reason = sanitize_code_value(entry.get("reason"));
            let delivery_channel = entry
                .get("deliveryChannel")
                .and_then(Value::as_str)
                .and_then(allow_delivery_channel);
            if delivery_channel == Some("mcp") && listed.contains(skill_id) && !failed {
                continue;
            }
            let missing = opt_bool(entry, "missing");
            let body_delivered_to_worker = !failed
                && !missing
                && prompt_dispatched
                && delivery_channel == Some("inline_body")
                && opt_bool(entry, "bodyDeliveredToWorker");
            let inline = body_delivered_to_worker.then_some(entry);
            out.push(json!({
                "skillId": skill_id,
                "status": status,
                "bodyStatus": status,
                "referenceStatus": Value::Null,
                "source": inline.and_then(|item| item.get("source")?.as_str()).filter(|s| validate_catalog_source(s)),
                "version": inline.and_then(|item| item.get("version")?.as_str()).filter(|v| validate_catalog_version(v)),
                "approvalVersion": Value::Null,
                "bodyBytes": Value::Null,
                "bodySha256": Value::Null,
                "referenceBytes": Value::Null,
                "reason": reason,
                "deliveryChannel": delivery_channel,
                "hostRead": opt_bool(entry, "hostRead"),
                "bodyDeliveredToWorker": body_delivered_to_worker,
                "workerReadConfirmed": false,
                "workerReadStatus": "unobservable",
                "missing": missing,
                "truncated": false,
                "unobservable": !failed,
            }));
        }
    }
    out
}

fn parse_delivery_status(value: Option<&Value>) -> Option<&'static str> {
    match value.and_then(Value::as_str)? {
        "listed" => Some("listed"),
        "delivered" => Some("delivered"),
        "failed" => Some("failed"),
        "unobservable" => Some("unobservable"),
        _ => None,
    }
}

fn allow_skill_transport(raw: &str) -> Option<&'static str> {
    match raw {
        "host" => Some("host"),
        "stdio" => Some("stdio"),
        "stdio_config" => Some("stdio_config"),
        "sandboxed_stdio" => Some("sandboxed_stdio"),
        "unknown" => Some("unknown"),
        _ => None,
    }
}

fn allow_delivery_channel(raw: &str) -> Option<&'static str> {
    match raw {
        "staged_path" => Some("staged_path"),
        "inline_body" => Some("inline_body"),
        "mcp" => Some("mcp"),
        _ => None,
    }
}

fn is_safe_provider_id(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
        && !raw.contains("..")
}

fn sanitize_code_value(value: Option<&Value>) -> Option<String> {
    let raw = value.and_then(Value::as_str)?;
    let bytes = raw.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || raw.contains("..")
        || !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        || !bytes.iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b':')
        })
    {
        return None;
    }
    Some(raw.to_string())
}

fn opt_bool(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn opt_u64(map: &Map<String, Value>, key: &str) -> u64 {
    map.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn opt_positive_u64(value: &Value) -> Option<u64> {
    value.as_u64().filter(|&v| v > 0)
}
