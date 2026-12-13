use std::collections::BTreeMap;

use af_protocol::policy::normalize_provider_key;
use af_protocol::review_policy::{
    DEFAULT_ACCOUNT_ID, LegacyReviewConfig, LegacyReviewSlot, MAX_REVIEW_ROUNDS, MIN_REVIEW_ROUNDS,
    ReviewModelSupport, ReviewPolicy, ReviewPolicyError, ReviewPolicyErrorCode,
    ReviewProviderSupport, ReviewSupportCatalog, legacy_max_slot_cap, parse_af_review_refusal_code,
    validate_review_max_rounds,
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

pub fn parse_extended_policy_request(body: &Value) -> Result<ReviewPolicy, ReviewPolicyError> {
    let candidate_val = match body.get("policy") {
        Some(policy_val) => policy_val.clone(),
        None => {
            let Some(obj) = body.as_object() else {
                return Err(ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidRequest,
                    "Review policy payload must be a JSON object",
                ));
            };
            let mut filtered = Map::new();
            for (k, v) in obj {
                if k != "projectId" && k != "project" {
                    filtered.insert(k.clone(), v.clone());
                }
            }
            Value::Object(filtered)
        }
    };

    let Some(obj) = candidate_val.as_object() else {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRequest,
            "Field 'policy' must be a JSON object",
        ));
    };

    if let Some(raw_rounds) = obj.get("max_rounds").or_else(|| obj.get("maxRounds")) {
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

    match obj.get("slots") {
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

    serde_json::from_value::<ReviewPolicy>(candidate_val).map_err(|err| {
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

pub fn summarize_provider_accounts(
    accounts: &[Value],
    provider: &str,
) -> (usize, Vec<String>, Vec<String>) {
    let mut count = 0usize;
    let mut labels = Vec::new();
    let mut ids = Vec::new();
    for acc in accounts {
        let acc_provider = acc
            .get("providerKind")
            .or_else(|| acc.get("provider"))
            .and_then(Value::as_str)
            .map(normalize_provider_key);
        if acc_provider.as_deref() != Some(provider) {
            continue;
        }
        if acc.get("enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if acc.get("archivedAt").is_some_and(|v| !v.is_null()) {
            continue;
        }
        count += 1;
        if let Some(id) = acc
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ids.push(id.to_string());
        }
        if let Some(label) = acc
            .get("label")
            .or_else(|| acc.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            labels.push(label.to_string());
        }
    }
    (count, labels, ids)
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

fn extract_show_unit_accounts(unit: &Value) -> Option<Vec<String>> {
    let arr = unit
        .get("accounts")
        .or_else(|| unit.get("allowed_accounts"))
        .or_else(|| unit.get("allowedAccounts"))
        .and_then(Value::as_array)?;
    let mut ids = Vec::new();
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
        if let Some(id) = candidate
            && !ids.iter().any(|existing| existing == id)
        {
            ids.push(id.to_string());
        }
    }
    Some(ids)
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

        let allowed_accounts = show_unit
            .and_then(extract_show_unit_accounts)
            .unwrap_or_else(|| {
                let (_, _, mut db_ids) = summarize_provider_accounts(accounts, &provider);
                if db_ids.is_empty() && usable {
                    db_ids.push(DEFAULT_ACCOUNT_ID.to_string());
                }
                db_ids
            });

        providers.push(ReviewProviderSupport {
            provider,
            usable,
            unusable_reason,
            supports_effort,
            allowed_accounts,
            models,
            enforce_model_catalog,
        });
    }

    let runner_parallel_cap = status
        .get("maxParallelCap")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_else(|| legacy_max_slot_cap(allow_agy_review));

    ReviewSupportCatalog {
        providers,
        allow_agy_review,
        runner_parallel_cap,
    }
}
