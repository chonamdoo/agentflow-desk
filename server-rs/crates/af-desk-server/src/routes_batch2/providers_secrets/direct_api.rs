use std::collections::HashSet;

use af_vault::VaultError;
use af_vault::keychain_file::KeychainOnlyFile;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::{
    DbError, PatchApiKey, db_error_response, extract_non_empty_api_key, is_direct_api_account,
    json_error_opts, json_response_opts, load_account_status_context, new_uuid, remove_probe_entry,
    run_db, take_patch_api_key, wrap_provider_account_with_status,
};
use crate::capability::{Capability, Reason, unavailable_response};
use crate::routes_batch2::Batch2Context;

const CREATE_FIELDS: [&str; 6] = [
    "id",
    "providerKind",
    "label",
    "authMode",
    "apiKey",
    "enabled",
];
const PATCH_FIELDS: [&str; 4] = ["providerKind", "label", "enabled", "apiKey"];

pub(super) fn canonical_kind(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

fn is_account_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=63).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn key_name(id: &str) -> String {
    format!("provider.{id}.apiKey")
}

fn has_field_outside(body: &Value, allowed: &[&str]) -> bool {
    body.as_object()
        .is_some_and(|obj| obj.keys().any(|key| !allowed.contains(&key.as_str())))
}

fn key_file(ctx: &Batch2Context<'_>) -> KeychainOnlyFile {
    KeychainOnlyFile::new(ctx.data_dir, ctx.state.direct_api_keystore())
}

pub(super) fn configured_key_names(ctx: &Batch2Context<'_>) -> HashSet<String> {
    key_file(ctx)
        .names()
        .map(|names| names.into_iter().collect())
        .unwrap_or_default()
}

pub(super) fn uses_key_file(account: &Value) -> bool {
    let Some(id) = account["id"].as_str() else {
        return false;
    };
    is_direct_api_account(account)
        && is_account_id(id)
        && account["vaultSecretRef"].as_str() == Some(format!("vault:{}", key_name(id)).as_str())
}

pub(super) fn account_key_name(account: &Value) -> Option<String> {
    if !uses_key_file(account) {
        return None;
    }
    account["id"].as_str().map(key_name)
}

fn invalid_request(ctx: &Batch2Context<'_>, message: &str) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        message,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn key_error_response(
    err: &VaultError,
    capability: Capability,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        VaultError::IoFailure(_) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            "Failed to store secret",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        _ => unavailable_response(
            capability,
            Reason::MissingDependency,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn restore_failed_response(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::INTERNAL_SERVER_ERROR,
        "write_failed",
        "The account change failed and the stored key could not be restored; register the key again",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub(super) async fn create(
    ctx: &Batch2Context<'_>,
    mut body: Value,
    raw_kind: &str,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let Some(capability) = Capability::for_direct_api_runtime(raw_kind) else {
        return invalid_request(ctx, "Unsupported providerKind");
    };
    if has_field_outside(&body, &CREATE_FIELDS) {
        return invalid_request(
            ctx,
            "Direct API accounts accept only id, providerKind, label, authMode, apiKey, enabled",
        );
    }
    if body.get("authMode").and_then(Value::as_str) != Some("api_key") {
        return invalid_request(ctx, "Direct API accounts require authMode api_key");
    }
    let Some(api_key) = extract_non_empty_api_key(&mut body) else {
        return invalid_request(ctx, "API key is required");
    };
    let id = match body.get("id") {
        None | Some(Value::Null) => new_uuid(),
        Some(Value::String(raw)) => raw.clone(),
        Some(_) => return invalid_request(ctx, "Invalid account id"),
    };
    if !is_account_id(&id) {
        return invalid_request(ctx, "Invalid account id");
    }
    let name = key_name(&id);
    let Some(obj) = body.as_object_mut() else {
        return invalid_request(ctx, "Request body must be an object");
    };
    obj.insert(
        "providerKind".to_string(),
        Value::String(canonical_kind(raw_kind)),
    );
    obj.insert("id".to_string(), Value::String(id.clone()));
    obj.insert(
        "vaultSecretRef".to_string(),
        Value::String(format!("vault:{name}")),
    );
    let _serial = ctx.state.direct_api_lock.lock().await;
    let lookup_id = id.clone();
    match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await {
        Ok(_) => {
            return json_error_opts(
                StatusCode::CONFLICT,
                "provider_account_exists",
                "A provider account with this id already exists",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(DbError::NotFound { .. }) => {}
        Err(err) => return db_error_response(err, &b1),
    }
    let file = key_file(ctx);
    let previous = match file.put(&name, &api_key) {
        Ok(previous) => previous,
        Err(err) => return key_error_response(&err, capability, ctx),
    };
    match run_db(ctx.db, move |db| db.create_provider_account_with_key(&body)).await {
        Ok(acc) => {
            let status_ctx = load_account_status_context(ctx).await;
            let wrapped = wrap_provider_account_with_status(acc, &status_ctx);
            json_response_opts(StatusCode::CREATED, &wrapped, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => {
            if file.restore(&name, previous).is_err() {
                return restore_failed_response(ctx);
            }
            db_error_response(err, &b1)
        }
    }
}

pub(super) async fn patch(
    ctx: &Batch2Context<'_>,
    id: String,
    mut body: Value,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if has_field_outside(&body, &PATCH_FIELDS) {
        return invalid_request(
            ctx,
            "Direct API accounts accept only label, enabled, apiKey, providerKind",
        );
    }
    let api_key = match take_patch_api_key(&mut body) {
        Ok(PatchApiKey::Omitted) => None,
        Ok(PatchApiKey::Provided(v)) => Some(v),
        Err(msg) => return invalid_request(ctx, msg),
    };
    let _serial = ctx.state.direct_api_lock.lock().await;
    let lookup_id = id.clone();
    let existing = match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await {
        Ok(acc) => acc,
        Err(err) => return db_error_response(err, &b1),
    };
    let Some(capability) = existing["providerKind"]
        .as_str()
        .and_then(Capability::for_direct_api_runtime)
    else {
        return invalid_request(ctx, "Unsupported providerKind");
    };
    if let Some(requested) = body.get("providerKind")
        && requested.as_str().map(canonical_kind)
            != existing["providerKind"].as_str().map(canonical_kind)
    {
        return invalid_request(ctx, "providerKind cannot be changed");
    }
    if api_key.is_some() && !uses_key_file(&existing) {
        return invalid_request(
            ctx,
            "This account does not store its key in the direct API key file; recreate it",
        );
    }
    let owner_data_dir = ctx.data_dir.to_path_buf();
    let invalidate_probe = api_key.is_some() || body.get("enabled").is_some();
    let patch_id = id.clone();
    let res = if let Some(key_value) = api_key {
        let name = key_name(&id);
        let file = key_file(ctx);
        let previous = match file.put(&name, &key_value) {
            Ok(previous) => previous,
            Err(err) => return key_error_response(&err, capability, ctx),
        };
        let res = run_db(ctx.db, move |db| {
            db.update_provider_account_with_key_rotation(&id, &body, Some(owner_data_dir.as_path()))
        })
        .await;
        if res.is_err() && file.restore(&name, previous).is_err() {
            return restore_failed_response(ctx);
        }
        res
    } else {
        run_db(ctx.db, move |db| {
            db.update_provider_account_for_actor(&id, &body, Some(owner_data_dir.as_path()))
        })
        .await
    };
    match res {
        Ok(acc) => {
            if invalidate_probe {
                remove_probe_entry(ctx.data_dir, &patch_id);
            }
            let status_ctx = load_account_status_context(ctx).await;
            let wrapped = wrap_provider_account_with_status(acc, &status_ctx);
            json_response_opts(StatusCode::OK, &wrapped, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

pub(super) async fn delete(
    ctx: &Batch2Context<'_>,
    id: String,
    capability: Capability,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let file = key_file(ctx);
    let name = key_name(&id);
    let previous = match file.remove(&name) {
        Ok(previous) => previous,
        Err(err) => return key_error_response(&err, capability, ctx),
    };
    let delete_id = id.clone();
    match run_db(ctx.db, move |db| {
        db.delete_provider_account_revoking_key(&delete_id)
    })
    .await
    {
        Ok(()) => {
            remove_probe_entry(ctx.data_dir, &id);
            json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => {
            if file.restore(&name, previous).is_err() {
                return restore_failed_response(ctx);
            }
            db_error_response(err, &b1)
        }
    }
}
