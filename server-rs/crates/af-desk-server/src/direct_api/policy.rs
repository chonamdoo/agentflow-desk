use af_desk_db::direct_api_binding::{
    BINDING_SELECTION_CONFLICT, BotRuntimeSelection, DIRECT_API_HOST_NOT_ALLOWED,
    DIRECT_MODEL_REQUIRED, DirectApiBindingSnapshot, canonical_direct_api_harness,
};
use af_desk_db::settings::{
    disabled_providers_from_settings, read_http_endpoint_hosts, read_owner_autonomy_cap,
    read_provider_allowlist, read_unattended_autonomy_cap,
};
use af_desk_db::{DIRECT_API_BINDING_CHANGED, DeskDb};
use af_policy::{
    AccountCandidate, AllowlistEntry, AutonomyInput, AutonomyLevel, ElevationGrant, HostMode,
    ModelResolutionInput, PolicyDecision, PolicyDenyReason, PolicyInput, PolicyModelTarget,
    ProtectedPathInput, ProviderContractInput, StopInput, effective_policy,
};
use serde_json::Value;

use crate::policy_shadow::is_bot_scope_paused;

use super::types::{DirectApiCallContext, DirectApiError, DirectApiTurnPin};

pub(crate) struct LivePolicyState {
    pub(crate) estop_epoch: i64,
    pub(crate) http_endpoint_hosts: Vec<String>,
    pub(crate) settings: Value,
    host_mode: HostMode,
    estop_active: bool,
    bot_paused: bool,
    project_paused: bool,
}

impl LivePolicyState {
    pub(crate) fn load(
        db: &DeskDb,
        settings: Value,
        host_mode: HostMode,
        bot_id: &str,
        project_id: Option<&str>,
    ) -> Result<Self, DirectApiError> {
        let (estop_active, _, estop_epoch) =
            db.get_estop_state().map_err(DirectApiError::from_db)?;
        let bot_paused = is_bot_scope_paused(db, bot_id);
        let project_paused = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pid) => db
                .automation_project_pause_for_target(None, pid)
                .map_err(DirectApiError::from_db)?,
            None => false,
        };
        let http_endpoint_hosts = read_http_endpoint_hosts(&settings);
        Ok(Self {
            estop_epoch,
            http_endpoint_hosts,
            settings,
            host_mode,
            estop_active,
            bot_paused,
            project_paused,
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

fn explicit_allowlist_entries(settings: &Value) -> Vec<AllowlistEntry> {
    let Some(entries) = read_provider_allowlist(settings) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let provider = canonical_direct_api_harness(&entry.provider)?;
            Some(AllowlistEntry {
                provider: provider.to_string(),
                model: entry.model,
                account: entry.account,
            })
        })
        .collect()
}

fn build_policy_input(live: &LivePolicyState, call: &DirectApiCallContext) -> PolicyInput {
    let owner_cap = AutonomyLevel::from_str_lossy(read_owner_autonomy_cap(&live.settings))
        .unwrap_or(AutonomyLevel::Full);
    let unattended_cap =
        AutonomyLevel::from_str_lossy(read_unattended_autonomy_cap(&live.settings))
            .unwrap_or(AutonomyLevel::Full);
    let grant = if is_owner_actor(&call.actor) {
        ElevationGrant::Owner
    } else {
        ElevationGrant::Absent
    };
    let model_input = ModelResolutionInput {
        provider: call.runtime.as_str().to_string(),
        requested_model: Some(call.model.clone()),
        default_model: None,
        requested_account: AccountCandidate {
            account: call.account_id.clone(),
            ready: true,
        },
        backup_switch_enabled: false,
        backup_accounts: Vec::new(),
        allowlist: explicit_allowlist_entries(&live.settings),
    };
    PolicyInput {
        stop: StopInput {
            host_mode: live.host_mode,
            estop: live.estop_active,
            scope_paused: live.bot_paused,
            project_paused: live.project_paused,
        },
        disabled_providers: disabled_providers_from_settings(&live.settings),
        target: PolicyModelTarget::Provider(model_input),
        protected_paths: ProtectedPathInput::default(),
        autonomy: AutonomyInput {
            requested: AutonomyLevel::ReadOnly,
            shape_cap: AutonomyLevel::ReadOnly,
            owner_cap,
            unattended_cap,
            parent_cap: AutonomyLevel::Full,
            attended: true,
            grant,
            is_blackbox: false,
        },
        provider_contract: ProviderContractInput::default(),
    }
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

pub(crate) fn evaluate_pre_binding(
    live: &LivePolicyState,
    call: &DirectApiCallContext,
    capability_available: bool,
) -> Result<(), DirectApiError> {
    let decision = effective_policy(&build_policy_input(live, call));
    if let PolicyDecision::Deny(
        reason @ (PolicyDenyReason::HostBootHold
        | PolicyDenyReason::EstopActive
        | PolicyDenyReason::ScopePaused
        | PolicyDenyReason::ProjectPaused
        | PolicyDenyReason::ProviderDisabled),
    ) = decision
    {
        return Err(deny(reason, "Direct API call denied by policy"));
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

pub(crate) fn evaluate_model_via_effective_policy(
    live: &LivePolicyState,
    call: &DirectApiCallContext,
) -> Result<(), DirectApiError> {
    let model = call.model.trim();
    if model.is_empty() || model.eq_ignore_ascii_case("default") {
        return Err(DirectApiError::new(
            DIRECT_MODEL_REQUIRED,
            400,
            "Direct API calls require an explicit model",
        ));
    }
    match effective_policy(&build_policy_input(live, call)) {
        PolicyDecision::Allow { .. } => Ok(()),
        PolicyDecision::Deny(reason) => Err(deny(reason, "Direct API call denied by policy")),
    }
}

pub(crate) fn evaluate_binding_and_pin(
    db: &DeskDb,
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
    let selection = db
        .bot_runtime_selection(&binding.bot_id)
        .map_err(DirectApiError::from_db)?;
    let selection_conflict = match selection {
        BotRuntimeSelection::InstalledConflict => true,
        BotRuntimeSelection::DirectApi(sel) => {
            sel.conflict
                || canonical_direct_api_harness(&sel.harness) != Some(binding.runtime.as_str())
                || sel.model.as_deref().is_some_and(|m| m != binding.model)
                || sel
                    .account_id
                    .as_deref()
                    .is_some_and(|a| a != binding.account_id)
        }
        BotRuntimeSelection::Unchanged => false,
    };
    if selection_conflict
        || binding.runtime != call.runtime.as_str()
        || binding.model != call.model
        || binding.account_id != call.account_id
    {
        return Err(DirectApiError::new(
            BINDING_SELECTION_CONFLICT,
            409,
            "Direct API call selection conflicts with bot binding",
        ));
    }
    evaluate_model_via_effective_policy(live, call)
}
