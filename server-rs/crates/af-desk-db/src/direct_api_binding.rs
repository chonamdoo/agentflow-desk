use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::{
    BotProviderPreference, OwnerOnlyReason, StoredProviderPreference,
    stored_provider_preference_on_conn,
};
use crate::settings::{read_http_endpoint_hosts, try_read_settings_json};
use crate::write::with_write_tx;
use crate::write_bots::{ProviderBindingWrite, inspect_text_clean, persist_provider_binding_on_tx};

pub const DIRECT_API_BINDING_INVALID: &str = "direct_api_binding_invalid";
pub const DIRECT_MODEL_REQUIRED: &str = "direct_model_required";
pub const DIRECT_API_HOST_NOT_ALLOWED: &str = "direct_api_host_not_allowed";
pub const BINDING_SELECTION_CONFLICT: &str = "binding_selection_conflict";

type DirectAccountRow = (String, String, Option<String>, bool, Option<String>);

const DIRECT_BINDING_FIELDS: [&str; 5] = ["bindingId", "harness", "model", "authMode", "accountId"];

pub fn direct_api_fixed_host(harness: &str) -> Option<&'static str> {
    match harness {
        "anthropic-messages" => Some("api.anthropic.com"),
        "openai-responses" => Some("api.openai.com"),
        "google-generate-content" => Some("generativelanguage.googleapis.com"),
        _ => None,
    }
}

pub fn canonical_direct_api_harness(raw: &str) -> Option<&'static str> {
    const IDS: [&str; 3] = [
        "anthropic-messages",
        "openai-responses",
        "google-generate-content",
    ];
    let key = raw.trim().to_ascii_lowercase().replace('_', "-");
    IDS.into_iter().find(|id| *id == key)
}

pub fn direct_api_vault_ref(account_id: &str) -> String {
    format!("vault:provider.{account_id}.apiKey")
}

pub fn direct_api_host_allowed(data_dir: Option<&Path>, harness: &str) -> bool {
    let Some(host) = direct_api_fixed_host(harness) else {
        return false;
    };
    let Some(dir) = data_dir else {
        return false;
    };
    let Ok(settings) = try_read_settings_json(dir) else {
        return false;
    };
    read_http_endpoint_hosts(&settings)
        .iter()
        .any(|allowed| allowed == host)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiSelection {
    pub harness: String,
    pub model: Option<String>,
    pub account_id: Option<String>,
    pub conflict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotRuntimeSelection {
    Unchanged,
    InstalledConflict,
    DirectApi(DirectApiSelection),
}

struct DirectBindingRequest {
    harness: String,
    model: String,
    account_id: String,
}

struct StoredBinding {
    harness: String,
    model: String,
    account_id: Option<String>,
}

fn invalid(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: DIRECT_API_BINDING_INVALID,
        message: message.into(),
    }
}

fn trimmed_some(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn parse_direct_binding_request(
    binding_id: &str,
    body: &Value,
) -> Result<DirectBindingRequest, DbError> {
    let Some(obj) = body.as_object() else {
        return Err(invalid("Direct API binding body must be a JSON object"));
    };
    if obj
        .keys()
        .any(|key| !DIRECT_BINDING_FIELDS.contains(&key.as_str()))
    {
        return Err(invalid("Direct API bindings do not accept unknown fields"));
    }
    let bid = binding_id.trim();
    if bid.is_empty() {
        return Err(invalid("bindingId must be non-empty"));
    }
    match obj.get("bindingId") {
        None => {}
        Some(Value::String(raw)) if raw.trim() == bid => {}
        Some(_) => return Err(invalid("bindingId must match the binding in the URL")),
    }
    let harness = match obj.get("harness") {
        Some(Value::String(raw)) if direct_api_fixed_host(raw.trim()).is_some() => {
            raw.trim().to_string()
        }
        _ => return Err(invalid("harness must be a canonical direct API runtime id")),
    };
    match obj.get("authMode") {
        Some(Value::String(raw)) if raw.trim() == "vault_ref" => {}
        _ => return Err(invalid("authMode must be 'vault_ref'")),
    }
    let account_id = match obj.get("accountId") {
        Some(Value::String(raw)) if !raw.trim().is_empty() => raw.trim().to_string(),
        _ => return Err(invalid("accountId is required")),
    };
    let model = match obj.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => trimmed_some(Some(raw)),
        Some(_) => return Err(invalid("model must be a string")),
    };
    let Some(model) = model.filter(|m| !m.eq_ignore_ascii_case("default")) else {
        return Err(DbError::InvalidInput {
            code: DIRECT_MODEL_REQUIRED,
            message: "Direct API bindings need an explicit model".to_string(),
        });
    };
    inspect_text_clean(bid)?;
    inspect_text_clean(&model)?;
    inspect_text_clean(&account_id)?;
    Ok(DirectBindingRequest {
        harness,
        model,
        account_id,
    })
}

fn ensure_direct_account_on_conn(
    conn: &Connection,
    account_id: &str,
    harness: &str,
) -> Result<(), DbError> {
    let row: Option<DirectAccountRow> = conn
        .query_row(
            "SELECT provider_kind, auth_mode, vault_secret_ref, enabled, archived_at \
             FROM provider_accounts WHERE id = ?1 LIMIT 1",
            [account_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((provider_kind, auth_mode, vault_secret_ref, enabled, archived_at)) = row else {
        return Err(DbError::NotFound {
            code: "provider_account_not_found",
            message: format!("Provider account {account_id} not found"),
        });
    };
    if vault_secret_ref.as_deref() != Some(direct_api_vault_ref(account_id).as_str()) {
        return Err(invalid(format!(
            "Provider account {account_id} is not an owner-registered direct API account"
        )));
    }
    if !enabled || archived_at.is_some() {
        return Err(invalid(format!(
            "Provider account {account_id} is not active"
        )));
    }
    if canonical_direct_api_harness(&provider_kind) != Some(harness) {
        return Err(invalid(format!(
            "Provider account {account_id} does not belong to runtime {harness}"
        )));
    }
    if auth_mode != "api_key" {
        return Err(invalid(format!(
            "Provider account {account_id} must use authMode 'api_key'"
        )));
    }
    Ok(())
}

fn channel_bindings_open_on_conn(
    conn: &Connection,
    bot_id: &str,
    slug: &str,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(
        "SELECT owner_only_chat, allowlist_json FROM bot_channel_bindings \
         WHERE bot_id = ?1 OR bot_id = ?2",
    )?;
    let rows = stmt
        .query_map(params![bot_id, slug], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().any(|(owner_only_col, allow_raw)| {
        let allow_owner_only = serde_json::from_str::<Value>(&allow_raw)
            .ok()
            .and_then(|v| v.get("ownerOnlyChat").and_then(Value::as_bool));
        owner_only_col == 0 || allow_owner_only == Some(false)
    }))
}

fn ensure_linked_bots_owner_only_on_conn(
    conn: &Connection,
    binding_id: &str,
) -> Result<(), DbError> {
    let linked: Vec<(String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT bot_id, slug FROM bots WHERE binding_id = ?1 \
             UNION SELECT b.bot_id, b.slug FROM bot_route_steps brs \
             INNER JOIN bots b ON b.bot_id = brs.bot_id WHERE brs.binding_id = ?1 \
             ORDER BY 1",
        )?;
        stmt.query_map([binding_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?
    };
    for (bot_id, slug) in linked {
        if channel_bindings_open_on_conn(conn, &bot_id, &slug)? {
            let reason = OwnerOnlyReason::DirectApi;
            return Err(DbError::ForbiddenForBot {
                code: reason.code(),
                message: format!(
                    "{} on all channel bindings (botId: {bot_id})",
                    reason.message()
                ),
                bot_id,
            });
        }
    }
    Ok(())
}

fn stored_binding_on_conn(
    conn: &Connection,
    binding_id: Option<&str>,
) -> Result<Option<StoredBinding>, DbError> {
    let Some(bid) = binding_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    Ok(conn
        .query_row(
            "SELECT harness, model, account_id FROM provider_bindings \
             WHERE binding_id = ?1 LIMIT 1",
            [bid],
            |r| {
                Ok(StoredBinding {
                    harness: r.get(0)?,
                    model: r.get(1)?,
                    account_id: r.get(2)?,
                })
            },
        )
        .optional()?)
}

fn account_kind_on_conn(
    conn: &Connection,
    account_id: &str,
) -> Result<Option<&'static str>, DbError> {
    Ok(conn
        .query_row(
            "SELECT provider_kind FROM provider_accounts WHERE id = ?1 LIMIT 1",
            [account_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(|kind| canonical_direct_api_harness(&kind)))
}

fn preference_direct_runtime_on_conn(
    conn: &Connection,
    harness: Option<&str>,
    account_id: Option<&str>,
) -> Result<Option<&'static str>, DbError> {
    if let Some(h) = harness.and_then(canonical_direct_api_harness) {
        return Ok(Some(h));
    }
    match account_id {
        Some(aid) => account_kind_on_conn(conn, aid),
        None => Ok(None),
    }
}

pub(crate) fn bot_runtime_selection_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<BotRuntimeSelection, DbError> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT bot_id, binding_id FROM bots WHERE bot_id = ?1 OR slug = ?1 \
             ORDER BY bot_id = ?1 DESC LIMIT 1",
            [bot_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((canonical_id, binding_id)) = row else {
        return Ok(BotRuntimeSelection::Unchanged);
    };
    let binding = stored_binding_on_conn(conn, binding_id.as_deref())?;
    let binding_harness = binding
        .as_ref()
        .and_then(|b| canonical_direct_api_harness(&b.harness));
    let pref = match stored_provider_preference_on_conn(conn, &canonical_id)? {
        StoredProviderPreference::Valid(pref) => pref,
        StoredProviderPreference::Missing => BotProviderPreference::default(),
        StoredProviderPreference::Corrupt => {
            let Some(harness) = binding_harness else {
                return Ok(BotRuntimeSelection::Unchanged);
            };
            return Ok(BotRuntimeSelection::DirectApi(DirectApiSelection {
                harness: harness.to_string(),
                model: None,
                account_id: None,
                conflict: true,
            }));
        }
    };
    let pref_harness = trimmed_some(pref.harness.as_deref());
    let pref_model = trimmed_some(pref.model.as_deref());
    let pref_account = trimmed_some(pref.account_id.as_deref());
    if let Some(h) = pref_harness.as_deref()
        && canonical_direct_api_harness(h).is_none()
    {
        let account_direct = match pref_account.as_deref() {
            Some(aid) => account_kind_on_conn(conn, aid)?.is_some(),
            None => false,
        };
        if binding_harness.is_some() || account_direct {
            return Ok(BotRuntimeSelection::InstalledConflict);
        }
        return Ok(BotRuntimeSelection::Unchanged);
    }
    let pref_direct =
        preference_direct_runtime_on_conn(conn, pref_harness.as_deref(), pref_account.as_deref())?;
    if let Some(harness) = pref_direct {
        let conflict = match binding.as_ref() {
            None => true,
            Some(b) => {
                canonical_direct_api_harness(&b.harness) != Some(harness)
                    || pref_model.as_deref() != Some(b.model.trim())
                    || pref_account.as_deref()
                        != b.account_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
            }
        };
        return Ok(BotRuntimeSelection::DirectApi(DirectApiSelection {
            harness: harness.to_string(),
            model: pref_model,
            account_id: pref_account,
            conflict,
        }));
    }
    let (Some(binding), Some(binding_harness)) = (binding, binding_harness) else {
        return Ok(BotRuntimeSelection::Unchanged);
    };
    if pref_harness.is_some() || pref_account.is_some() {
        return Ok(BotRuntimeSelection::InstalledConflict);
    }
    let binding_model = binding.model.trim().to_string();
    let conflict = pref_model
        .as_deref()
        .is_some_and(|model| model != binding_model);
    Ok(BotRuntimeSelection::DirectApi(DirectApiSelection {
        harness: binding_harness.to_string(),
        model: Some(binding_model),
        account_id: trimmed_some(binding.account_id.as_deref()),
        conflict,
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiBindingAuthorization {
    actor: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiBindingSnapshot {
    pub bot_id: String,
    pub binding_id: String,
    pub binding_generation: i64,
    pub policy_epoch: i64,
    pub runtime: String,
    pub model: String,
    pub account_id: String,
    pub vault_ref: String,
    pub key_generation: i64,
}

fn validate_owner_actor(raw: &str) -> Result<String, DbError> {
    let actor = raw.trim();
    let Some(suffix) = actor.strip_prefix("desktop_owner:") else {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: "Direct API binding writes require a desktop owner actor".to_string(),
        });
    };
    if suffix.trim().is_empty() {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: "Direct API binding writes require a non-empty desktop owner actor"
                .to_string(),
        });
    }
    inspect_text_clean(actor)?;
    Ok(actor.to_string())
}

pub trait DirectApiBindingStore {
    fn owner_authorization(actor: &str) -> Result<DirectApiBindingAuthorization, DbError>;

    fn upsert_verified_direct_api_binding(
        &self,
        binding_id: &str,
        body: &Value,
        authorization: &DirectApiBindingAuthorization,
    ) -> Result<Value, DbError>;

    fn load_verified_direct_api_binding(
        &self,
        bot_id: &str,
    ) -> Result<DirectApiBindingSnapshot, DbError>;
}

impl DirectApiBindingStore for DeskDb {
    fn owner_authorization(actor: &str) -> Result<DirectApiBindingAuthorization, DbError> {
        Ok(DirectApiBindingAuthorization {
            actor: validate_owner_actor(actor)?,
        })
    }

    fn upsert_verified_direct_api_binding(
        &self,
        binding_id: &str,
        body: &Value,
        authorization: &DirectApiBindingAuthorization,
    ) -> Result<Value, DbError> {
        let actor = validate_owner_actor(&authorization.actor)?;
        let request = parse_direct_binding_request(binding_id, body)?;
        let bid = binding_id.trim().to_string();
        let vault_ref = direct_api_vault_ref(&request.account_id);
        let host_allowed = direct_api_host_allowed(self.data_dir(), &request.harness);
        let now = chrono::Utc::now().timestamp_millis();
        let affected_bots = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_direct_account_on_conn(tx, &request.account_id, &request.harness)?;
                if !host_allowed {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_HOST_NOT_ALLOWED,
                        message: format!(
                            "Runtime {} needs its fixed host in providers.httpEndpointHosts",
                            request.harness
                        ),
                    });
                }
                ensure_linked_bots_owner_only_on_conn(tx, &bid)?;
                persist_provider_binding_on_tx(
                    tx,
                    self.data_dir(),
                    &ProviderBindingWrite {
                        binding_id: &bid,
                        harness: &request.harness,
                        model: &request.model,
                        auth_mode: "vault_ref",
                        vault_ref: Some(&vault_ref),
                        endpoint: None,
                        adapter: None,
                        account_id: Some(&request.account_id),
                        account_key_present: true,
                        write_mode_actor: Some(&actor),
                    },
                    now,
                )
            })
        })?;
        Ok(json!({
            "bindingId": bid,
            "harness": request.harness,
            "model": request.model,
            "authMode": "vault_ref",
            "vaultRef": vault_ref,
            "endpoint": Value::Null,
            "adapter": Value::Null,
            "accountId": request.account_id,
            "affectedBots": affected_bots,
        }))
    }

    fn load_verified_direct_api_binding(
        &self,
        bot_id: &str,
    ) -> Result<DirectApiBindingSnapshot, DbError> {
        let host_check_dir = self.data_dir();
        self.with_conn(|conn| {
            let bot_row: Option<(String, String, Option<String>, i64, i64)> = conn
                .query_row(
                    "SELECT bot_id, state, binding_id, binding_generation, policy_epoch \
                     FROM bots WHERE bot_id = ?1 OR slug = ?1 \
                     ORDER BY bot_id = ?1 DESC LIMIT 1",
                    [bot_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((canonical_bot_id, bot_state, binding_id, binding_generation, policy_epoch)) =
                bot_row
            else {
                return Err(DbError::NotFound {
                    code: "bot_not_found",
                    message: format!("Bot {bot_id} not found"),
                });
            };
            if bot_state == "archived" {
                return Err(DbError::Conflict {
                    code: "bot_archived",
                    message: format!("Bot {canonical_bot_id} is archived"),
                });
            }
            if bot_state == "estopped" {
                return Err(DbError::Forbidden {
                    code: "estop_active",
                    message: format!("Bot {canonical_bot_id} is estopped"),
                });
            }
            let Some(binding_id) = binding_id.filter(|s| !s.trim().is_empty()) else {
                return Err(DbError::Conflict {
                    code: "bot_binding_missing",
                    message: format!("Bot {canonical_bot_id} has no provider binding"),
                });
            };
            let row: Option<(
                String,
                String,
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
            )> = conn
                .query_row(
                    "SELECT harness, model, auth_mode, vault_ref, endpoint, adapter, account_id \
                     FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
                    [&binding_id],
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
            let Some((harness, model, auth_mode, vault_ref, endpoint, adapter, account_id)) = row
            else {
                return Err(DbError::NotFound {
                    code: "binding_not_found",
                    message: format!("Provider binding {binding_id} not found"),
                });
            };
            if direct_api_fixed_host(&harness).is_none() {
                return Err(invalid(format!(
                    "Binding {binding_id} harness '{harness}' is not a direct API runtime"
                )));
            }
            if auth_mode != "vault_ref" || endpoint.is_some() || adapter.is_some() {
                return Err(invalid(format!(
                    "Direct API binding {binding_id} must use vault_ref with no endpoint or adapter"
                )));
            }
            let model = model.trim().to_string();
            if model.is_empty() || model.eq_ignore_ascii_case("default") {
                return Err(DbError::InvalidInput {
                    code: DIRECT_MODEL_REQUIRED,
                    message: "Direct API bindings need an explicit model".to_string(),
                });
            }
            let Some(account_id) = trimmed_some(account_id.as_deref()) else {
                return Err(invalid(format!(
                    "Direct API binding {binding_id} requires accountId"
                )));
            };
            let expected_vault_ref = direct_api_vault_ref(&account_id);
            if vault_ref.as_deref() != Some(expected_vault_ref.as_str()) {
                return Err(invalid(format!(
                    "Direct API binding {binding_id} vaultRef mismatch"
                )));
            }
            ensure_direct_account_on_conn(conn, &account_id, &harness)?;
            if !direct_api_host_allowed(host_check_dir, &harness) {
                return Err(DbError::Conflict {
                    code: DIRECT_API_HOST_NOT_ALLOWED,
                    message: format!(
                        "Runtime {harness} needs its fixed host in providers.httpEndpointHosts"
                    ),
                });
            }
            let slug: String = conn.query_row(
                "SELECT slug FROM bots WHERE bot_id = ?1 LIMIT 1",
                [&canonical_bot_id],
                |r| r.get(0),
            )?;
            if channel_bindings_open_on_conn(conn, &canonical_bot_id, &slug)? {
                let reason = OwnerOnlyReason::DirectApi;
                return Err(DbError::ForbiddenForBot {
                    code: reason.code(),
                    message: format!(
                        "{} on all channel bindings (botId: {canonical_bot_id})",
                        reason.message()
                    ),
                    bot_id: canonical_bot_id,
                });
            }
            let key_generation: Option<i64> = conn
                .query_row(
                    "SELECT generation FROM provider_account_key_generations \
                     WHERE account_id = ?1 AND registration_id IS NOT NULL LIMIT 1",
                    [&account_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(key_generation) = key_generation.filter(|g| *g >= 1) else {
                return Err(DbError::Conflict {
                    code: "provider_account_key_missing",
                    message: format!(
                        "Direct API account {account_id} has no registered key generation"
                    ),
                });
            };
            Ok(DirectApiBindingSnapshot {
                bot_id: canonical_bot_id,
                binding_id,
                binding_generation,
                policy_epoch,
                runtime: harness,
                model,
                account_id,
                vault_ref: expected_vault_ref,
                key_generation,
            })
        })
    }
}

impl DeskDb {
    pub fn check_direct_api_binding(
        &self,
        binding_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let request = parse_direct_binding_request(binding_id, body)?;
        let bid = binding_id.trim().to_string();
        let host_allowed = direct_api_host_allowed(self.data_dir(), &request.harness);
        self.with_conn(|conn| {
            ensure_direct_account_on_conn(conn, &request.account_id, &request.harness)?;
            if !host_allowed {
                return Err(DbError::Conflict {
                    code: DIRECT_API_HOST_NOT_ALLOWED,
                    message: format!(
                        "Runtime {} needs its fixed host in providers.httpEndpointHosts",
                        request.harness
                    ),
                });
            }
            ensure_linked_bots_owner_only_on_conn(conn, &bid)
        })?;
        Ok(json!({
            "bindingId": bid,
            "harness": request.harness,
            "model": request.model,
            "authMode": "vault_ref",
            "vaultRef": direct_api_vault_ref(&request.account_id),
            "endpoint": Value::Null,
            "adapter": Value::Null,
            "accountId": request.account_id,
        }))
    }

    pub fn bot_runtime_selection(&self, bot_id: &str) -> Result<BotRuntimeSelection, DbError> {
        self.with_conn(|conn| bot_runtime_selection_on_conn(conn, bot_id))
    }
}
