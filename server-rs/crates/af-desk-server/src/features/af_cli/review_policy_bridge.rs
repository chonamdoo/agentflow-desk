use std::collections::{BTreeMap, BTreeSet};

use af_protocol::policy::normalize_provider_key;
use af_protocol::review_policy::{
    DEFAULT_ACCOUNT_ID, LegacyReviewConfig, LegacyReviewSlot, MAX_REVIEW_ROUNDS, MIN_REVIEW_ROUNDS,
    ReviewModelSupport, ReviewPolicy, ReviewPolicyError, ReviewPolicyErrorCode,
    ReviewProviderSupport, ReviewSupportCatalog, is_safe_review_revision, legacy_max_slot_cap,
    parse_af_review_refusal_code, validate_review_max_rounds,
};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::providers::SupportedProvider;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::cli::AfInvokeResult;

pub struct AuthorizedProviderAccounts {
    pub count: usize,
    pub labels: Vec<String>,
    pub ids: Vec<String>,
    pub allowed_accounts: Vec<String>,
}

pub fn is_extended_policy_request(body: &Value) -> bool {
    if body.get("policy").is_some()
        || body.get("parallel").is_some()
        || body.get("maxRounds").is_some()
        || body.get("max_rounds").is_some()
        || body.get("revision").is_some()
    {
        return true;
    }
    body.get("slots")
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter().any(|entry| {
                entry.get("id").is_some()
                    || entry.get("primary").is_some()
                    || entry.get("backups").is_some()
                    || entry.get("accountId").is_some()
                    || entry.get("account_id").is_some()
            })
        })
}

fn parse_optional_revision_field(raw: Option<&Value>) -> Result<Option<String>, ReviewPolicyError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(s) = val.as_str() else {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRevision,
            "Field 'revision' must be a valid non-empty revision token",
        ));
    };
    let trimmed = s.trim();
    if !is_safe_review_revision(trimmed) {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRevision,
            "Field 'revision' must be a valid non-empty revision token",
        ));
    }
    Ok(Some(trimmed.to_string()))
}

pub fn parse_extended_policy_request(body: &Value) -> Result<ReviewPolicy, ReviewPolicyError> {
    let mut candidate_obj = match body.get("policy") {
        Some(policy_val) => {
            let Some(policy_map) = policy_val.as_object() else {
                return Err(ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidRequest,
                    "Field 'policy' must be a JSON object",
                ));
            };
            let outer_revision = parse_optional_revision_field(body.get("revision"))?;
            let inner_revision = parse_optional_revision_field(policy_map.get("revision"))?;
            let mut merged = policy_map.clone();
            match (outer_revision, inner_revision) {
                (Some(outer), Some(inner)) if outer != inner => {
                    return Err(ReviewPolicyError::new(
                        ReviewPolicyErrorCode::ReviewRevisionConflict,
                        format!(
                            "Top-level revision '{outer}' conflicts with policy.revision '{inner}'"
                        ),
                    ));
                }
                (Some(outer), _) => {
                    merged.insert("revision".to_string(), Value::String(outer));
                }
                (None, Some(inner)) => {
                    merged.insert("revision".to_string(), Value::String(inner));
                }
                (None, None) => {}
            }
            merged
        }
        None => {
            let Some(obj) = body.as_object() else {
                return Err(ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidRequest,
                    "Review policy payload must be a JSON object",
                ));
            };
            let parsed_revision = parse_optional_revision_field(obj.get("revision"))?;
            let mut filtered = Map::new();
            for (k, v) in obj {
                if k != "projectId" && k != "project" {
                    filtered.insert(k.clone(), v.clone());
                }
            }
            if let Some(rev) = parsed_revision {
                filtered.insert("revision".to_string(), Value::String(rev));
            }
            filtered
        }
    };

    if let Some(raw_rounds) = candidate_obj
        .get("max_rounds")
        .or_else(|| candidate_obj.get("maxRounds"))
    {
        let Some(rounds_u64) = raw_rounds.as_u64() else {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidMaxRounds,
                format!(
                    "Field 'max_rounds' must be an integer between {MIN_REVIEW_ROUNDS} and {MAX_REVIEW_ROUNDS}"
                ),
            ));
        };
        let Ok(rounds_u8) = u8::try_from(rounds_u64) else {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidMaxRounds,
                format!(
                    "Field 'max_rounds' must be between {MIN_REVIEW_ROUNDS} and {MAX_REVIEW_ROUNDS}; got {rounds_u64}"
                ),
            ));
        };
        validate_review_max_rounds(rounds_u8)?;
    }

    match candidate_obj.get("slots") {
        Some(Value::Array(arr)) if arr.is_empty() => {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::EmptySlots,
                "Field 'slots' must contain at least one review slot",
            ));
        }
        None => {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::EmptySlots,
                "Field 'slots' must contain at least one review slot",
            ));
        }
        Some(Value::Array(_)) => {}
        Some(_) => {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidRequest,
                "Field 'slots' must be an array",
            ));
        }
    }

    if candidate_obj.get("revision").is_some_and(Value::is_null) {
        candidate_obj.remove("revision");
    }

    serde_json::from_value::<ReviewPolicy>(Value::Object(candidate_obj)).map_err(|err| {
        ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRequest,
            format!("Invalid review policy payload: {err}"),
        )
    })
}

pub fn parse_legacy_config_request(body: &Value) -> Result<LegacyReviewConfig, ReviewPolicyError> {
    let Some(slots_arr) = body.get("slots").and_then(Value::as_array) else {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRequest,
            "Field 'slots' must be a non-empty array",
        ));
    };
    let Some(max_parallel) = body
        .get("maxParallel")
        .or_else(|| body.get("max_parallel"))
        .and_then(Value::as_u64)
    else {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRequest,
            "Field 'maxParallel' must be a positive integer",
        ));
    };

    let mut slots = Vec::with_capacity(slots_arr.len());
    for entry in slots_arr {
        let Some(provider) = entry.get("provider").and_then(Value::as_str) else {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidProvider,
                "Each review slot requires a 'provider' string",
            ));
        };
        let model =
            extract_optional_string(entry.get("model"), ReviewPolicyErrorCode::InvalidModel)?;
        let effort =
            extract_optional_string(entry.get("effort"), ReviewPolicyErrorCode::InvalidEffort)?;
        slots.push(LegacyReviewSlot {
            provider: provider.to_string(),
            model,
            effort,
        });
    }

    Ok(LegacyReviewConfig {
        slots,
        max_parallel,
    })
}

fn extract_optional_string(
    raw: Option<&Value>,
    code: ReviewPolicyErrorCode,
) -> Result<Option<String>, ReviewPolicyError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(s) = val.as_str() else {
        return Err(ReviewPolicyError::new(
            code,
            "Token field must be a string or null",
        ));
    };
    Ok(Some(s.to_string()))
}

fn parse_stdout_review_refusal(stdout: &str) -> Option<(ReviewPolicyErrorCode, Option<String>)> {
    let val = serde_json::from_str::<Value>(stdout.trim()).ok()?;
    let raw_code = val
        .get("refused")
        .or_else(|| val.get("code"))
        .or_else(|| val.get("error").and_then(|e| e.get("code")))
        .and_then(Value::as_str)?;
    let code = ReviewPolicyErrorCode::from_code_str(raw_code)?;
    let msg = val
        .get("message")
        .or_else(|| val.get("error").and_then(|e| e.get("message")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some((code, msg))
}

fn first_non_empty_line(raw: &str) -> Option<&str> {
    raw.lines().map(str::trim).find(|line| !line.is_empty())
}

pub fn map_af_write_failure(
    out: &AfInvokeResult,
    default_code: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if out.timed_out {
        return Some(json_error_opts(
            StatusCode::GATEWAY_TIMEOUT,
            "af_timeout",
            "af command timed out",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if out.code == Some(0) {
        return None;
    }
    let exit_code = out.code.unwrap_or(-1);
    if exit_code == 78 {
        let msg = first_non_empty_line(&out.stderr)
            .or_else(|| first_non_empty_line(&out.stdout))
            .map(ToString::to_string)
            .unwrap_or_else(|| "af exited with code 78".to_string());
        return Some(json_error_opts(
            StatusCode::CONFLICT,
            ReviewPolicyErrorCode::KitTooOld.as_str(),
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if exit_code == 2 {
        if let Some((code, stdout_msg)) = parse_stdout_review_refusal(&out.stdout) {
            let msg = stdout_msg
                .or_else(|| first_non_empty_line(&out.stderr).map(ToString::to_string))
                .unwrap_or_else(|| format!("af refused with {}", code.as_str()));
            let status = StatusCode::from_u16(code.http_status())
                .unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
            return Some(json_error_opts(
                status,
                code.as_str(),
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if let Some((code, stderr_msg)) = parse_af_review_refusal_code(&out.stderr) {
            let status = StatusCode::from_u16(code.http_status())
                .unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
            return Some(json_error_opts(
                status,
                code.as_str(),
                &stderr_msg,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let msg = first_non_empty_line(&out.stderr)
            .or_else(|| first_non_empty_line(&out.stdout))
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("af exited with code {exit_code}"));
        return Some(json_error_opts(
            StatusCode::UNPROCESSABLE_ENTITY,
            default_code,
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let msg = first_non_empty_line(&out.stderr)
        .or_else(|| first_non_empty_line(&out.stdout))
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("af exited with code {exit_code}"));
    Some(json_error_opts(
        StatusCode::BAD_GATEWAY,
        "af_failed",
        &msg,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

pub fn review_policy_error_response(
    err: &ReviewPolicyError,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let status = StatusCode::from_u16(err.code.http_status()).unwrap_or(StatusCode::BAD_REQUEST);
    let mut error_obj = Map::new();
    error_obj.insert(
        "code".to_string(),
        Value::String(err.code.as_str().to_string()),
    );
    error_obj.insert("message".to_string(), Value::String(err.message.clone()));
    if let Some(ref provider) = err.provider {
        error_obj.insert("provider".to_string(), Value::String(provider.clone()));
    }
    if let Some(ref reason) = err.reason {
        error_obj.insert("reason".to_string(), Value::String(reason.clone()));
    }
    if let Some(ref slot_id) = err.slot_id {
        error_obj.insert("slotId".to_string(), Value::String(slot_id.clone()));
    }
    json_response_opts(
        status,
        &json!({ "error": Value::Object(error_obj) }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn collect_db_accounts_for_provider(
    accounts: &[Value],
    provider: &str,
) -> (Vec<(String, Option<String>)>, BTreeSet<String>) {
    let mut active = Vec::new();
    let mut inactive_ids = BTreeSet::new();
    for acc in accounts {
        let acc_provider = acc
            .get("providerKind")
            .or_else(|| acc.get("provider"))
            .and_then(Value::as_str)
            .map(normalize_provider_key);
        if acc_provider.as_deref() != Some(provider) {
            continue;
        }
        let id = acc
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let is_disabled = acc.get("enabled").and_then(Value::as_bool) == Some(false);
        let is_archived = acc.get("archivedAt").is_some_and(|v| !v.is_null());
        if is_disabled || is_archived {
            if let Some(inactive_id) = id {
                inactive_ids.insert(inactive_id);
            }
            continue;
        }
        let label = acc
            .get("label")
            .or_else(|| acc.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if let Some(active_id) = id {
            active.push((active_id, label));
        } else if let Some(lbl) = label {
            active.push((String::new(), Some(lbl)));
        }
    }
    (active, inactive_ids)
}

pub fn resolve_authorized_provider_accounts(
    raw_unit: Option<&Value>,
    db_accounts: &[Value],
    provider: &str,
    usable: bool,
) -> AuthorizedProviderAccounts {
    let (active_db, inactive_db) = collect_db_accounts_for_provider(db_accounts, provider);
    if let Some(show_entries) = raw_unit.and_then(extract_show_unit_accounts) {
        let db_labels_by_id: BTreeMap<&str, &str> = active_db
            .iter()
            .filter_map(|(id, label)| {
                if id.is_empty() {
                    None
                } else {
                    label.as_deref().map(|lbl| (id.as_str(), lbl))
                }
            })
            .collect();
        let mut ids = Vec::new();
        let mut labels = Vec::new();
        for (id, show_label) in show_entries {
            if inactive_db.contains(&id) {
                continue;
            }
            if let Some(lbl) = db_labels_by_id
                .get(id.as_str())
                .copied()
                .map(ToString::to_string)
                .or(show_label)
            {
                labels.push(lbl);
            }
            ids.push(id);
        }
        let count = ids.len();
        return AuthorizedProviderAccounts {
            count,
            labels,
            allowed_accounts: ids.clone(),
            ids,
        };
    }

    let mut ids = Vec::new();
    let mut labels = Vec::new();
    let count = active_db.len();
    for (id, label) in active_db {
        if !id.is_empty() {
            ids.push(id);
        }
        if let Some(lbl) = label {
            labels.push(lbl);
        }
    }
    let allowed_accounts = if ids.is_empty() && usable {
        vec![DEFAULT_ACCOUNT_ID.to_string()]
    } else {
        ids.clone()
    };
    AuthorizedProviderAccounts {
        count,
        labels,
        ids,
        allowed_accounts,
    }
}

fn extract_show_unit_models(unit: &Value) -> Option<Vec<ReviewModelSupport>> {
    let arr = unit.get("models").and_then(Value::as_array)?;
    let mut models = Vec::new();
    for item in arr {
        if let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            models.push(ReviewModelSupport {
                id: id.to_string(),
                resolved_id: None,
                efforts: None,
            });
            continue;
        }
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let resolved_id = item
            .get("resolvedId")
            .or_else(|| item.get("resolved_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let efforts = item
            .get("efforts")
            .and_then(Value::as_array)
            .map(|eff_arr| {
                eff_arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            });
        models.push(ReviewModelSupport {
            id: id.to_string(),
            resolved_id,
            efforts,
        });
    }
    Some(models)
}

fn extract_show_unit_accounts(unit: &Value) -> Option<Vec<(String, Option<String>)>> {
    let arr = unit
        .get("accounts")
        .or_else(|| unit.get("allowed_accounts"))
        .or_else(|| unit.get("allowedAccounts"))
        .and_then(Value::as_array)?;
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for item in arr {
        let candidate = item
            .as_str()
            .or_else(|| {
                item.get("id")
                    .or_else(|| item.get("account_id"))
                    .or_else(|| item.get("accountId"))
                    .and_then(Value::as_str)
            })
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let label = item
            .get("label")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if let Some(id) = candidate
            && !out.iter().any(|(existing, _)| existing == id)
        {
            out.push((id.to_string(), label));
        }
    }
    Some(out)
}

pub fn build_review_support_catalog(
    status: &Value,
    show_val: Option<&Value>,
    accounts: &[Value],
    allow_agy_review: bool,
    enforce_model_catalog: bool,
) -> ReviewSupportCatalog {
    let mut show_units_by_provider: BTreeMap<String, &Value> = BTreeMap::new();
    if let Some(arr) = show_val
        .and_then(|v| v.get("units"))
        .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(p) = item
                .get("provider")
                .and_then(Value::as_str)
                .map(normalize_provider_key)
                .filter(|s| !s.is_empty())
            {
                show_units_by_provider.entry(p).or_insert(item);
            }
        }
    }

    let mut providers = Vec::new();
    let units = status
        .get("units")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for unit in units {
        let Some(provider) = unit
            .get("provider")
            .and_then(Value::as_str)
            .map(normalize_provider_key)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let usable = unit.get("usable").and_then(Value::as_bool).unwrap_or(false);
        let unusable_reason = unit
            .get("reason")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let supports_effort = status
            .get("supportsEffort")
            .and_then(|m| m.get(&provider))
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                SupportedProvider::from_id(&provider)
                    .is_ok_and(|p| p.descriptor().models.reasoning_effort)
            });

        let show_unit = show_units_by_provider.get(&provider).copied();
        let models = show_unit
            .and_then(extract_show_unit_models)
            .unwrap_or_else(|| {
                status
                    .get("availableModels")
                    .and_then(|m| m.get(&provider))
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let id = item
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())?
                                    .to_string();
                                let resolved_id = item
                                    .get("resolvedId")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(ToString::to_string);
                                let efforts =
                                    item.get("efforts")
                                        .and_then(Value::as_array)
                                        .map(|eff_arr| {
                                            eff_arr
                                                .iter()
                                                .filter_map(Value::as_str)
                                                .map(str::trim)
                                                .filter(|s| !s.is_empty())
                                                .map(ToString::to_string)
                                                .collect()
                                        });
                                Some(ReviewModelSupport {
                                    id,
                                    resolved_id,
                                    efforts,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            });

        let resolved_accounts =
            resolve_authorized_provider_accounts(show_unit, accounts, &provider, usable);

        providers.push(ReviewProviderSupport {
            provider,
            usable,
            unusable_reason,
            supports_effort,
            allowed_accounts: resolved_accounts.allowed_accounts,
            models,
            enforce_model_catalog,
        });
    }

    let runner_parallel_cap = status
        .get("runnerMaxParallelCap")
        .or_else(|| status.get("maxParallelCap"))
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_else(|| legacy_max_slot_cap(allow_agy_review));

    ReviewSupportCatalog {
        providers,
        allow_agy_review,
        runner_parallel_cap,
    }
}
