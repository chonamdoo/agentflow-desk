use af_desk_db::direct_api_binding::{
    BINDING_SELECTION_CONFLICT, DIRECT_API_HOST_NOT_ALLOWED, DIRECT_MODEL_REQUIRED,
    DirectApiBindingSnapshot, canonical_direct_api_harness,
};
use af_desk_db::settings::{
    is_provider_disabled, read_http_endpoint_hosts, read_provider_allowlist,
};
use af_desk_db::{DIRECT_API_BINDING_CHANGED, DeskDb};
use af_policy::{HostMode, PolicyDenyReason};
use serde_json::Value;

use super::types::{DirectApiCallContext, DirectApiError, DirectApiRuntime, DirectApiTurnPin};

pub(crate) struct LivePolicyState {
    pub(crate) host_mode: HostMode,
    pub(crate) estop_active: bool,
    pub(crate) estop_epoch: i64,
    pub(crate) disabled_providers: Vec<String>,
    pub(crate) http_endpoint_hosts: Vec<String>,
    pub(crate) settings: Value,
}

impl LivePolicyState {
    pub(crate) fn load(
        db: &DeskDb,
        settings: Value,
        host_mode: HostMode,
    ) -> Result<Self, DirectApiError> {
        let (estop_active, _, estop_epoch) =
            db.get_estop_state().map_err(DirectApiError::from_db)?;
        let disabled_providers = af_desk_db::settings::disabled_providers_from_settings(&settings);
        let http_endpoint_hosts = read_http_endpoint_hosts(&settings);
        Ok(Self {
            host_mode,
            estop_active,
            estop_epoch,
            disabled_providers,
            http_endpoint_hosts,
            settings,
        })
    }
}

fn deny(reason: PolicyDenyReason, message: &str) -> DirectApiError {
    let status = reason.http_status().unwrap_or(409);
    DirectApiError::new(reason.as_str(), status, message)
}

fn is_owner_actor(actor: &str) -> bool {
    actor
        .trim()
        .strip_prefix("desktop_owner:")
        .is_some_and(|suffix| !suffix.trim().is_empty())
}

fn is_model_explicitly_allowed(
    settings: &Value,
    runtime: DirectApiRuntime,
    model: &str,
    account_id: &str,
) -> bool {
    let Some(entries) = read_provider_allowlist(settings) else {
        return false;
    };
    entries.iter().any(|entry| {
        canonical_direct_api_harness(&entry.provider) == Some(runtime.as_str())
            && entry.model == model
            && entry.account == account_id
    })
}

fn preference_matches_binding(
    call: &DirectApiCallContext,
    binding: &DirectApiBindingSnapshot,
) -> bool {
    if let Some(pref_harness) = call
        .preferred_harness
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && canonical_direct_api_harness(pref_harness) != Some(binding.runtime.as_str())
    {
        return false;
    }
    if let Some(pref_model) = call
        .preferred_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && pref_model != binding.model
    {
        return false;
    }
    if let Some(pref_account) = call
        .preferred_account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && pref_account != binding.account_id
    {
        return false;
    }
    true
}

pub(crate) fn verify_turn_pin(
    pin: &DirectApiTurnPin,
    live_estop_epoch: i64,
    binding: &DirectApiBindingSnapshot,
    call: &DirectApiCallContext,
) -> Result<(), DirectApiError> {
    if pin.estop_epoch != live_estop_epoch
        || pin.binding_generation != binding.binding_generation
        || pin.key_generation != binding.key_generation
        || pin.runtime.as_str() != binding.runtime
        || pin.model != binding.model
        || pin.account_id != binding.account_id
        || pin.runtime != call.runtime
        || pin.model != call.model
        || pin.account_id != call.account_id
    {
        return Err(DirectApiError::new(
            DIRECT_API_BINDING_CHANGED,
            409,
            "Direct API turn-pinned attributes changed before call",
        ));
    }
    Ok(())
}

pub(crate) fn evaluate_stop_disabled_flag_host_owner(
    live: &LivePolicyState,
    call: &DirectApiCallContext,
    capability_available: bool,
) -> Result<(), DirectApiError> {
    if live.host_mode != HostMode::Normal {
        return Err(deny(PolicyDenyReason::HostBootHold, "Host is in boot hold"));
    }
    if live.estop_active {
        return Err(deny(PolicyDenyReason::EstopActive, "E-stop is active"));
    }
    if call.scope_paused {
        return Err(deny(PolicyDenyReason::ScopePaused, "Scope is paused"));
    }
    if call.project_paused {
        return Err(deny(PolicyDenyReason::ProjectPaused, "Project is paused"));
    }
    if is_provider_disabled(call.runtime.as_str(), &live.disabled_providers) {
        return Err(deny(
            PolicyDenyReason::ProviderDisabled,
            "Direct API runtime is disabled in provider settings",
        ));
    }
    if !capability_available {
        return Err(DirectApiError::new(
            "capability_unavailable",
            503,
            "Direct API runtime capability is unavailable",
        ));
    }
    let pinned_host = call.runtime.fixed_host();
    if pinned_host.is_empty()
        || !live
            .http_endpoint_hosts
            .iter()
            .any(|h| h.eq_ignore_ascii_case(pinned_host))
    {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API runtime host is not in providers.httpEndpointHosts",
        ));
    }
    if !is_owner_actor(&call.actor) {
        return Err(DirectApiError::new(
            "direct_api_owner_only_required",
            403,
            "Direct API calls require the desktop owner",
        ));
    }
    Ok(())
}

pub(crate) fn evaluate_binding_and_model(
    live: &LivePolicyState,
    call: &DirectApiCallContext,
    binding: &DirectApiBindingSnapshot,
) -> Result<(), DirectApiError> {
    if let Some(pin) = call.turn_pin.as_ref() {
        verify_turn_pin(pin, live.estop_epoch, binding, call)?;
    } else if call.call_index > 0 {
        return Err(DirectApiError::new(
            DIRECT_API_BINDING_CHANGED,
            409,
            "Follow-up direct API call is missing turn pin",
        ));
    }
    if binding.runtime != call.runtime.as_str()
        || binding.model != call.model
        || binding.account_id != call.account_id
        || !preference_matches_binding(call, binding)
    {
        return Err(DirectApiError::new(
            BINDING_SELECTION_CONFLICT,
            409,
            "Direct API call selection conflicts with bot binding",
        ));
    }
    let model = call.model.trim();
    if model.is_empty() || model.eq_ignore_ascii_case("default") {
        return Err(DirectApiError::new(
            DIRECT_MODEL_REQUIRED,
            400,
            "Direct API calls require an explicit model",
        ));
    }
    if !is_model_explicitly_allowed(&live.settings, call.runtime, model, &call.account_id) {
        return Err(deny(
            PolicyDenyReason::ModelNotAllowed,
            "Direct API model and account pair is not in providers.allowlist",
        ));
    }
    Ok(())
}
