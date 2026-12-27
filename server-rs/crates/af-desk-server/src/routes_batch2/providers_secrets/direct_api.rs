use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_vault::VaultError;
use af_vault::keychain_file::{KeyEntry, KeychainOnlyFile};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;

use super::{
    DbError, PatchApiKey, db_error_response, extract_non_empty_api_key, is_direct_api_account,
    json_error_opts, json_response_opts, load_account_status_context_with_ready, new_uuid,
    remove_probe_entry, run_db, take_patch_api_key, wrap_provider_account_with_status,
};
use crate::capability::{Capability, Reason, unavailable_response};
use crate::routes_batch2::{Batch2Context, Batch2State};

const CREATE_FIELDS: [&str; 6] = [
    "id",
    "providerKind",
    "label",
    "authMode",
    "apiKey",
    "enabled",
];
const PATCH_FIELDS: [&str; 4] = ["providerKind", "label", "enabled", "apiKey"];
const LABEL_MAX_UTF16_UNITS: usize = 60;

pub(super) type SerialGuard = OwnedMutexGuard<()>;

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

fn label_is_invalid(body: &Value) -> bool {
    let Some(label) = body.get("label") else {
        return false;
    };
    let Some(text) = label.as_str() else {
        return true;
    };
    let units = text.trim().encode_utf16().count();
    !(1..=LABEL_MAX_UTF16_UNITS).contains(&units)
}

pub(super) async fn acquire(ctx: &Batch2Context<'_>) -> SerialGuard {
    Arc::clone(&ctx.state.direct_api_lock).lock_owned().await
}

pub(super) fn uses_key_file(account: &Value) -> bool {
    let Some(id) = account["id"].as_str() else {
        return false;
    };
    is_direct_api_account(account)
        && is_account_id(id)
        && account["vaultSecretRef"].as_str() == Some(format!("vault:{}", key_name(id)).as_str())
}

pub(super) fn key_ready(account: &Value, ready: &HashSet<String>) -> Option<bool> {
    if !is_direct_api_account(account) {
        return None;
    }
    Some(account["id"].as_str().is_some_and(|id| ready.contains(id)))
}

struct Env {
    db: Arc<DeskDb>,
    state: Arc<Batch2State>,
    data_dir: PathBuf,
}

impl Env {
    fn from_ctx(ctx: &Batch2Context<'_>) -> Self {
        Self {
            db: Arc::clone(ctx.db),
            state: Arc::clone(ctx.state),
            data_dir: ctx.data_dir.to_path_buf(),
        }
    }

    async fn key_op<T, F>(&self, op: F) -> Result<T, VaultError>
    where
        T: Send + 'static,
        F: FnOnce(&KeychainOnlyFile) -> Result<T, VaultError> + Send + 'static,
    {
        let file = KeychainOnlyFile::new(&self.data_dir, self.state.direct_api_keystore());
        let res = tokio::task::spawn_blocking(move || op(&file))
            .await
            .map_err(|err| VaultError::IoFailure(err.to_string()))?;
        match &res {
            Ok(_) => self.state.direct_api.mark_vault_accessible(true),
            Err(VaultError::ProtectedStorageUnavailable(_)) => {
                self.state.direct_api.mark_vault_accessible(false);
            }
            Err(_) => {}
        }
        res
    }

    async fn restore(&self, name: String, previous: Option<KeyEntry>) -> Result<(), VaultError> {
        self.key_op(move |file| file.restore(&name, previous)).await
    }
}

pub(super) async fn ready_account_ids(ctx: &Batch2Context<'_>) -> HashSet<String> {
    ready_ids(&Env::from_ctx(ctx)).await
}

async fn ready_ids(env: &Env) -> HashSet<String> {
    let registrations = run_db(&env.db, |db| db.provider_account_key_registrations())
        .await
        .unwrap_or_default();
    if registrations.is_empty() {
        return HashSet::new();
    }
    let stored = env
        .key_op(|file| file.registrations())
        .await
        .unwrap_or_default();
    registrations
        .into_iter()
        .filter(|(id, registration)| stored.get(&key_name(id)) == Some(registration))
        .map(|(id, _)| id)
        .collect()
}

enum Failure {
    Key(VaultError),
    Db(DbError),
    RestoreFailed,
    Exists,
}

async fn detach<T, F>(work: F) -> Result<T, Failure>
where
    T: Send + 'static,
    F: Future<Output = Result<T, Failure>> + Send + 'static,
{
    tokio::spawn(work)
        .await
        .unwrap_or_else(|err| Err(Failure::Key(VaultError::IoFailure(err.to_string()))))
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

fn failure_response(
    failure: Failure,
    capability: Capability,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    match failure {
        Failure::Exists => json_error_opts(
            StatusCode::CONFLICT,
            "provider_account_exists",
            "A provider account with this id already exists",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Failure::Db(err) => db_error_response(err, &b1),
        Failure::RestoreFailed => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            "The account change failed and the stored key could not be restored; register the key again",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Failure::Key(VaultError::IoFailure(_)) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            "Failed to store secret",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Failure::Key(_) => unavailable_response(
            capability,
            Reason::MissingDependency,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

async fn settle(env: &Env, account: Value) -> (Value, bool) {
    let ready = match account["id"].as_str() {
        Some(id) => ready_ids(env).await.contains(id),
        None => false,
    };
    (account, ready)
}

async fn account_response(
    ctx: &Batch2Context<'_>,
    status: StatusCode,
    settled: (Value, bool),
) -> Response<Full<Bytes>> {
    let (account, ready) = settled;
    let direct_ready = account["id"]
        .as_str()
        .filter(|_| ready)
        .map(ToString::to_string)
        .into_iter()
        .collect();
    let status_ctx = load_account_status_context_with_ready(ctx, direct_ready).await;
    let wrapped = wrap_provider_account_with_status(account, &status_ctx);
    json_response_opts(status, &wrapped, ctx.csp_host, ctx.skip_csp)
}

async fn undo_key_change(
    env: &Env,
    name: String,
    previous: Option<KeyEntry>,
    err: DbError,
) -> Failure {
    match env.restore(name, previous).await {
        Ok(()) => Failure::Db(err),
        Err(_) => Failure::RestoreFailed,
    }
}

pub async fn create(
    ctx: &Batch2Context<'_>,
    mut body: Value,
    raw_kind: &str,
) -> Response<Full<Bytes>> {
    let Some(capability) = Capability::for_direct_api_runtime(raw_kind) else {
        return invalid_request(ctx, "Unsupported providerKind");
    };
    if has_field_outside(&body, &CREATE_FIELDS) {
        return invalid_request(
            ctx,
            "Direct API accounts accept only id, providerKind, label, authMode, apiKey, enabled",
        );
    }
    if label_is_invalid(&body) {
        return invalid_request(ctx, "label must be 1-60 characters after trimming");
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
    if af_protocol::providers::is_host_login_account_id(&id) {
        return crate::routes_wave0::json_error_opts(
            StatusCode::BAD_REQUEST,
            "reserved_account_id",
            "Account id is reserved for the host CLI login",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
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
    let guard = acquire(ctx).await;
    let env = Env::from_ctx(ctx);
    let outcome = detach(async move {
        let _guard = guard;
        let lookup_id = id.clone();
        match run_db(&env.db, move |db| db.get_provider_account(&lookup_id)).await {
            Ok(_) => return Err(Failure::Exists),
            Err(DbError::NotFound { .. }) => {}
            Err(err) => return Err(Failure::Db(err)),
        }
        let check_id = id.clone();
        run_db(&env.db, move |db| {
            db.ensure_direct_api_account_change_allowed(&check_id)
        })
        .await
        .map_err(Failure::Db)?;
        let registration = new_uuid();
        let (put_name, put_registration) = (name.clone(), registration.clone());
        let previous = env
            .key_op(move |file| file.put(&put_name, &api_key, &put_registration))
            .await
            .map_err(Failure::Key)?;
        match run_db(&env.db, move |db| {
            db.create_provider_account_with_key(&body, &registration)
        })
        .await
        {
            Ok(account) => Ok(settle(&env, account).await),
            Err(err) => Err(undo_key_change(&env, name, previous, err).await),
        }
    })
    .await;
    match outcome {
        Ok(account) => account_response(ctx, StatusCode::CREATED, account).await,
        Err(failure) => failure_response(failure, capability, ctx),
    }
}

pub(super) async fn patch(
    ctx: &Batch2Context<'_>,
    guard: SerialGuard,
    id: String,
    existing: Value,
    mut body: Value,
) -> Response<Full<Bytes>> {
    if has_field_outside(&body, &PATCH_FIELDS) {
        return invalid_request(
            ctx,
            "Direct API accounts accept only label, enabled, apiKey, providerKind",
        );
    }
    if label_is_invalid(&body) {
        return invalid_request(ctx, "label must be 1-60 characters after trimming");
    }
    let api_key = match take_patch_api_key(&mut body) {
        Ok(PatchApiKey::Omitted) => None,
        Ok(PatchApiKey::Provided(v)) => Some(v),
        Err(msg) => return invalid_request(ctx, msg),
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
    let env = Env::from_ctx(ctx);
    let work_id = id.clone();
    let outcome = detach(async move {
        let _guard = guard;
        let Some(key_value) = api_key else {
            let account = run_db(&env.db, move |db| {
                db.update_provider_account_for_actor(
                    &work_id,
                    &body,
                    Some(owner_data_dir.as_path()),
                )
            })
            .await
            .map_err(Failure::Db)?;
            return Ok(settle(&env, account).await);
        };
        let check_id = work_id.clone();
        run_db(&env.db, move |db| {
            db.ensure_direct_api_account_change_allowed(&check_id)
        })
        .await
        .map_err(Failure::Db)?;
        let name = key_name(&work_id);
        let registration_lookup = work_id.clone();
        let registration = run_db(&env.db, move |db| {
            Ok(db
                .provider_account_key_registrations()?
                .remove(&registration_lookup))
        })
        .await
        .map_err(Failure::Db)?
        .unwrap_or_else(new_uuid);
        let (put_name, put_registration) = (name.clone(), registration.clone());
        let previous = env
            .key_op(move |file| file.put(&put_name, &key_value, &put_registration))
            .await
            .map_err(Failure::Key)?;
        match run_db(&env.db, move |db| {
            db.update_provider_account_with_key_rotation(
                &work_id,
                &body,
                Some(owner_data_dir.as_path()),
                &registration,
            )
        })
        .await
        {
            Ok(account) => Ok(settle(&env, account).await),
            Err(err) => Err(undo_key_change(&env, name, previous, err).await),
        }
    })
    .await;
    match outcome {
        Ok(account) => {
            if invalidate_probe {
                remove_probe_entry(ctx.data_dir, &id);
            }
            account_response(ctx, StatusCode::OK, account).await
        }
        Err(failure) => failure_response(failure, capability, ctx),
    }
}

pub(super) async fn delete(
    ctx: &Batch2Context<'_>,
    guard: SerialGuard,
    id: String,
    capability: Capability,
) -> Response<Full<Bytes>> {
    let env = Env::from_ctx(ctx);
    let work_id = id.clone();
    let outcome = detach(async move {
        let _guard = guard;
        let check_id = work_id.clone();
        run_db(&env.db, move |db| {
            db.ensure_direct_api_account_change_allowed(&check_id)
        })
        .await
        .map_err(Failure::Db)?;
        let name = key_name(&work_id);
        let remove_name = name.clone();
        let previous = env
            .key_op(move |file| file.remove(&remove_name))
            .await
            .map_err(Failure::Key)?;
        match run_db(&env.db, move |db| {
            db.delete_provider_account_revoking_key(&work_id)
        })
        .await
        {
            Ok(()) => Ok(json!({ "ok": true })),
            Err(err) => Err(undo_key_change(&env, name, previous, err).await),
        }
    })
    .await;
    match outcome {
        Ok(body) => {
            remove_probe_entry(ctx.data_dir, &id);
            json_response_opts(StatusCode::OK, &body, ctx.csp_host, ctx.skip_csp)
        }
        Err(failure) => failure_response(failure, capability, ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::create;
    use http::StatusCode;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn direct_api_create_rejects_reserved_ids_before_syntax_check() {
        let dir = std::env::temp_dir().join(format!(
            "af-direct-reserved-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = std::sync::Arc::new(af_desk_db::DeskDb::open_in_memory(None).expect("db"));
        let state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = crate::auth::IngressMode::Local;
        let ctx = crate::routes_batch2::Batch2Context {
            db: &db,
            state: &state,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: &ingress,
            attach_session: None,
            actor: "desktop_owner:local-human",
            origin: None,
            peer_ip: None,
            bearer_token: None,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &dir,
            host_state: &host_state,
            model_discovery: None,
            install_token: "",
            version: "test",
            port: 0,
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            content_type: Some("application/json"),
            body: &[],
        };
        for reserved in [
            "default:claude",
            "host:codex",
            "DEFAULT",
            " default ",
            "host",
            "HOST",
            " host ",
        ] {
            let body = json!({
                "id": reserved,
                "providerKind": "openai-responses",
                "label": "Reserved Direct",
                "authMode": "api_key",
                "apiKey": "sk-test-placeholder-0000",
            });
            let res = create(&ctx, body, "openai-responses").await;
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{reserved:?}");
            let bytes = res.into_body().collect().await.expect("body").to_bytes();
            let parsed: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(
                parsed["error"]["code"], "reserved_account_id",
                "{reserved:?}"
            );
        }
        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
