use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use af_desk_db::direct_api_binding::{DIRECT_API_BINDING_INVALID, DirectApiBindingStore};
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::{
    DIRECT_API_BINDING_CHANGED, DeskDb, DirectApiCallId, DirectApiCallLedger,
    DirectApiReleaseReason, DirectApiReservation, DirectApiReserveOutcome, DirectApiSettleOutcome,
    DirectApiSettlement,
};
use af_policy::HostMode;
use af_vault::keychain_file::KeychainOnlyFile;
use af_vault::keystore::MasterKeyStore;
use tokio::sync::{Mutex, watch};

use super::policy::{
    LivePolicyState, evaluate_model_via_effective_policy, evaluate_pre_binding,
    evaluate_selection_conflict, verify_turn_pin,
};
use super::pricing::{
    DirectApiPricingCatalog, compute_max_reservation_micro_usd, pricing_unavailable,
};
use super::transport::{
    DirectApiHttpRequest, DirectApiHttpResponse, DirectApiTransport, DirectApiTransportError,
    ValidatedDirectApiTarget, build_auth_header,
};
use super::types::{
    DirectApiCallContext, DirectApiCallOutcome, DirectApiError, DirectApiRequest,
    DirectApiResponse, DirectApiRuntime, DirectApiSecret, DirectApiTurnPin,
};
use super::{anthropic_messages, google_generate_content, openai_responses};

pub type DirectApiKeyFuture<'a> =
    Pin<Box<dyn Future<Output = Result<DirectApiSecret, DirectApiError>> + Send + 'a>>;

pub trait DirectApiKeyProvider: Send + Sync {
    fn load_verified_key<'a>(&'a self, account_id: &'a str) -> DirectApiKeyFuture<'a>;
}

pub struct VaultDirectApiKeyProvider {
    pub db: Arc<DeskDb>,
    pub data_dir: PathBuf,
    pub keystore: Arc<dyn MasterKeyStore>,
}

impl DirectApiKeyProvider for VaultDirectApiKeyProvider {
    fn load_verified_key<'a>(&'a self, account_id: &'a str) -> DirectApiKeyFuture<'a> {
        let db = Arc::clone(&self.db);
        let data_dir = self.data_dir.clone();
        let keystore = Arc::clone(&self.keystore);
        let account_id = account_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let registrations = db
                    .provider_account_key_registrations()
                    .map_err(DirectApiError::from_db)?;
                let expected_registration = registrations
                    .into_iter()
                    .find(|(id, _)| id == &account_id)
                    .map(|(_, reg)| reg)
                    .ok_or_else(|| {
                        DirectApiError::new(
                            "account_unavailable",
                            409,
                            "Direct API account has no registered key",
                        )
                    })?;
                let key_name = format!("provider.{account_id}.apiKey");
                let file = KeychainOnlyFile::new(&data_dir, keystore);
                let entry = file.get(&key_name).map_err(|_| {
                    DirectApiError::new(
                        "capability_unavailable",
                        503,
                        "Direct API credential store is unavailable",
                    )
                })?;
                let Some(entry) = entry else {
                    return Err(DirectApiError::new(
                        "account_unavailable",
                        409,
                        "Direct API credential is missing",
                    ));
                };
                if entry.registration != expected_registration {
                    return Err(DirectApiError::new(
                        DIRECT_API_BINDING_CHANGED,
                        409,
                        "Direct API credential registration mismatch",
                    ));
                }
                DirectApiSecret::from_zeroizing(entry.value)
            })
            .await
            .map_err(|_| {
                DirectApiError::new(
                    "direct_api_ledger_error",
                    500,
                    "Direct API credential loader task failed",
                )
            })?
        })
    }
}

pub trait DirectApiCapabilityGate: Send + Sync {
    fn is_runtime_available(&self, runtime: DirectApiRuntime) -> bool;
}

pub struct ProductionCapabilityGate;

impl DirectApiCapabilityGate for ProductionCapabilityGate {
    fn is_runtime_available(&self, runtime: DirectApiRuntime) -> bool {
        let probe = crate::capability::ProbeCtx::default();
        matches!(
            crate::capability::capability_state(runtime.capability(), &probe),
            crate::capability::State::Available
        )
    }
}

fn encode_request_for_runtime(
    runtime: DirectApiRuntime,
    request: &DirectApiRequest,
) -> Result<Vec<u8>, DirectApiError> {
    match runtime {
        DirectApiRuntime::AnthropicMessages => anthropic_messages::encode_request(request),
        DirectApiRuntime::OpenaiResponses => openai_responses::encode_request(request),
        DirectApiRuntime::GoogleGenerateContent => google_generate_content::encode_request(request),
    }
}

fn build_target_for_runtime(
    runtime: DirectApiRuntime,
    model: &str,
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    match runtime {
        DirectApiRuntime::AnthropicMessages => anthropic_messages::build_target(allowed_hosts),
        DirectApiRuntime::OpenaiResponses => openai_responses::build_target(allowed_hosts),
        DirectApiRuntime::GoogleGenerateContent => {
            google_generate_content::build_target(model, allowed_hosts)
        }
    }
}

fn extra_headers_for_runtime(runtime: DirectApiRuntime) -> Vec<(&'static str, &'static str)> {
    match runtime {
        DirectApiRuntime::AnthropicMessages => anthropic_messages::extra_headers(),
        DirectApiRuntime::OpenaiResponses | DirectApiRuntime::GoogleGenerateContent => Vec::new(),
    }
}

fn parse_response_for_runtime(
    runtime: DirectApiRuntime,
    response: &DirectApiHttpResponse,
) -> Result<DirectApiResponse, DirectApiError> {
    match runtime {
        DirectApiRuntime::AnthropicMessages => anthropic_messages::parse_response(response),
        DirectApiRuntime::OpenaiResponses => openai_responses::parse_response(response),
        DirectApiRuntime::GoogleGenerateContent => {
            google_generate_content::parse_response(response)
        }
    }
}

fn is_account_unavailable_db_code(code: &str) -> bool {
    matches!(
        code,
        "provider_account_not_found"
            | "provider_account_key_missing"
            | "direct_api_binding_invalid"
    )
}

fn db_error_code(err: &af_desk_db::DbError) -> Option<&'static str> {
    match err {
        af_desk_db::DbError::NotFound { code, .. }
        | af_desk_db::DbError::Conflict { code, .. }
        | af_desk_db::DbError::InvalidInput { code, .. }
        | af_desk_db::DbError::Forbidden { code, .. }
        | af_desk_db::DbError::ForbiddenForBot { code, .. } => Some(*code),
        _ => None,
    }
}

fn map_binding_load_error(err: af_desk_db::DbError, is_follow_up: bool) -> DirectApiError {
    if is_follow_up
        && let Some(code) = db_error_code(&err)
        && matches!(
            code,
            "provider_account_not_found"
                | "provider_account_key_missing"
                | "binding_not_found"
                | "bot_binding_missing"
                | "direct_api_binding_invalid"
        )
    {
        return DirectApiError::new(
            DIRECT_API_BINDING_CHANGED,
            409,
            "Direct API binding changed or became unavailable before follow-up call",
        );
    }
    DirectApiError::from_db(err)
}

fn load_live_state_and_binding_sync(
    db: &DeskDb,
    data_dir: &Path,
    host_mode: HostMode,
    call: &DirectApiCallContext,
    capability_available: bool,
) -> Result<(LivePolicyState, af_desk_db::DirectApiBindingSnapshot), DirectApiError> {
    let settings = try_read_settings_json(data_dir).map_err(|_| {
        DirectApiError::new(
            DIRECT_API_BINDING_INVALID,
            500,
            "Failed to read settings for direct API policy check",
        )
    })?;
    let live = LivePolicyState::load(
        db,
        settings,
        host_mode,
        &call.bot_id,
        call.project_id.as_deref(),
        call.initiator_kind,
    )?;
    evaluate_pre_binding(&live, call, capability_available)?;
    let is_follow_up = call.turn_pin.is_some();
    if is_follow_up {
        let binding = db
            .load_verified_direct_api_binding(&call.bot_id)
            .map_err(|err| map_binding_load_error(err, true))?;
        if let Some(pin) = call.turn_pin.as_ref() {
            verify_turn_pin(pin, live.estop_epoch, &binding, call)?;
        }
        evaluate_selection_conflict(db, call, Some(&binding))?;
        evaluate_model_via_effective_policy(&live, call, true)?;
        return Ok((live, binding));
    }
    if call.call_index > 0 {
        return Err(DirectApiError::new(
            DIRECT_API_BINDING_CHANGED,
            409,
            "Follow-up direct API call is missing turn pin",
        ));
    }
    let binding_result = db.load_verified_direct_api_binding(&call.bot_id);
    let binding_ref = binding_result.as_ref().ok();
    evaluate_selection_conflict(db, call, binding_ref)?;
    let (binding_opt, account_ready) = match binding_result {
        Ok(binding) => (Some(binding), true),
        Err(err) => {
            let code = db_error_code(&err);
            if code.is_some_and(is_account_unavailable_db_code) {
                (None, false)
            } else {
                return Err(DirectApiError::from_db(err));
            }
        }
    };
    evaluate_model_via_effective_policy(&live, call, account_ready)?;
    let binding = binding_opt.ok_or_else(|| {
        DirectApiError::new(
            "account_unavailable",
            409,
            "Direct API account is unavailable",
        )
    })?;
    Ok((live, binding))
}

async fn load_live_state_and_binding(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    host_mode: HostMode,
    call: &DirectApiCallContext,
    capability_gate: &dyn DirectApiCapabilityGate,
) -> Result<(LivePolicyState, af_desk_db::DirectApiBindingSnapshot), DirectApiError> {
    let db = Arc::clone(db);
    let data_dir = data_dir.to_path_buf();
    let call = call.clone();
    let capability_available = capability_gate.is_runtime_available(call.runtime);
    tokio::task::spawn_blocking(move || {
        load_live_state_and_binding_sync(&db, &data_dir, host_mode, &call, capability_available)
    })
    .await
    .map_err(|_| {
        DirectApiError::new(
            "direct_api_ledger_error",
            500,
            "Direct API policy evaluation task failed",
        )
    })?
}

fn release_never_attempted(db: &DeskDb, permit_id: &DirectApiCallId) {
    if let Err(err) = db.release_direct_api_call(permit_id, DirectApiReleaseReason::NeverAttempted)
    {
        eprintln!("direct_api: failed to release reservation: {err}");
    }
}

fn mark_unknown_outcome(db: &DeskDb, permit_id: &DirectApiCallId) {
    if let Err(err) = db.mark_direct_api_call_unknown(permit_id) {
        eprintln!("direct_api: failed to mark reservation unknown: {err}");
    }
}

async fn wait_for_cancel_only(rx: &mut watch::Receiver<bool>) {
    if rx.wait_for(|cancelled| *cancelled).await.is_err() {
        std::future::pending::<()>().await;
    }
}

pub struct DirectApiExecutorConfig {
    pub db: Arc<DeskDb>,
    pub data_dir: PathBuf,
    pub transport: Arc<dyn DirectApiTransport>,
    pub pricing: Arc<dyn DirectApiPricingCatalog>,
    pub keys: Arc<dyn DirectApiKeyProvider>,
    pub account_lock: Arc<Mutex<()>>,
    pub host_mode: HostMode,
    pub capability_gate: Arc<dyn DirectApiCapabilityGate>,
}

pub struct DirectApiCallExecutor {
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    transport: Arc<dyn DirectApiTransport>,
    pricing: Arc<dyn DirectApiPricingCatalog>,
    keys: Arc<dyn DirectApiKeyProvider>,
    account_lock: Arc<Mutex<()>>,
    host_mode: HostMode,
    capability_gate: Arc<dyn DirectApiCapabilityGate>,
}

pub trait DirectApiExecutor: Send + Sync {
    fn from_config(config: DirectApiExecutorConfig) -> Self
    where
        Self: Sized;

    fn execute<'a>(
        &'a self,
        call: &'a DirectApiCallContext,
        request: &'a DirectApiRequest,
        cancel_rx: Option<&'a mut watch::Receiver<bool>>,
    ) -> Pin<Box<dyn Future<Output = Result<DirectApiCallOutcome, DirectApiError>> + Send + 'a>>;
}

impl DirectApiExecutor for DirectApiCallExecutor {
    fn from_config(config: DirectApiExecutorConfig) -> Self {
        Self {
            db: config.db,
            data_dir: config.data_dir,
            transport: config.transport,
            pricing: config.pricing,
            keys: config.keys,
            account_lock: config.account_lock,
            host_mode: config.host_mode,
            capability_gate: config.capability_gate,
        }
    }

    fn execute<'a>(
        &'a self,
        call: &'a DirectApiCallContext,
        request: &'a DirectApiRequest,
        cancel_rx: Option<&'a mut watch::Receiver<bool>>,
    ) -> Pin<Box<dyn Future<Output = Result<DirectApiCallOutcome, DirectApiError>> + Send + 'a>>
    {
        Box::pin(async move {
            if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
                return Err(DirectApiError::new(
                    "direct_api_cancelled",
                    409,
                    "Direct API call cancelled before dispatch",
                ));
            }
            let (live, binding) = load_live_state_and_binding(
                &self.db,
                &self.data_dir,
                self.host_mode,
                call,
                self.capability_gate.as_ref(),
            )
            .await?;
            let rates = self
                .pricing
                .lookup_rates(call.runtime, &call.model)
                .ok_or_else(|| {
                    pricing_unavailable("No verified pricing rates for runtime/model")
                })?;
            if let Some(pin) = call.turn_pin.as_ref()
                && pin.rate_revision != rates.rate_revision
            {
                return Err(DirectApiError::new(
                    DIRECT_API_BINDING_CHANGED,
                    409,
                    "Direct API pricing rate_revision changed during turn",
                ));
            }
            let encoded_body = encode_request_for_runtime(call.runtime, request)?;
            let target =
                build_target_for_runtime(call.runtime, &request.model, &live.http_endpoint_hosts)?;
            if request.model.trim() != call.model.trim() {
                return Err(DirectApiError::invalid_request(
                    "Request model must match call context model",
                ));
            }
            let reserved_micro_usd = compute_max_reservation_micro_usd(
                encoded_body.len(),
                request.max_input_tokens,
                request.max_output_tokens,
                &rates,
            )?;
            let call_id = DirectApiCallId {
                bot_id: binding.bot_id.clone(),
                turn_id: call.turn_id.clone(),
                call_index: call.call_index,
            };
            let reservation = DirectApiReservation {
                id: call_id.clone(),
                runtime: binding.runtime.clone(),
                model: binding.model.clone(),
                account_id: binding.account_id.clone(),
                binding_generation: binding.binding_generation,
                key_generation: binding.key_generation,
                estop_epoch: live.estop_epoch,
                rate_revision: rates.rate_revision,
                reserved_micro_usd,
            };
            let permit = match self
                .db
                .reserve_direct_api_call(&reservation)
                .map_err(DirectApiError::from_db)?
            {
                DirectApiReserveOutcome::Fresh(permit) => permit,
                DirectApiReserveOutcome::Existing(record) => {
                    return Ok(DirectApiCallOutcome::Replayed(record));
                }
            };
            let permit_id = permit.call_id().clone();
            let pre_dispatch = {
                let _guard = self.account_lock.lock().await;
                if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
                    Err(DirectApiError::new(
                        "direct_api_cancelled",
                        409,
                        "Direct API call cancelled before dispatch",
                    ))
                } else {
                    match self.keys.load_verified_key(&binding.account_id).await {
                        Ok(secret) => {
                            if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
                                Err(DirectApiError::new(
                                    "direct_api_cancelled",
                                    409,
                                    "Direct API call cancelled before dispatch",
                                ))
                            } else {
                                match load_live_state_and_binding(
                                    &self.db,
                                    &self.data_dir,
                                    self.host_mode,
                                    call,
                                    self.capability_gate.as_ref(),
                                )
                                .await
                                {
                                    Ok((final_live, final_binding)) => {
                                        let initial_pin = DirectApiTurnPin {
                                            binding_generation: binding.binding_generation,
                                            runtime: call.runtime,
                                            model: binding.model.clone(),
                                            account_id: binding.account_id.clone(),
                                            key_generation: binding.key_generation,
                                            estop_epoch: live.estop_epoch,
                                            rate_revision: rates.rate_revision,
                                        };
                                        match verify_turn_pin(
                                            &initial_pin,
                                            final_live.estop_epoch,
                                            &final_binding,
                                            call,
                                        ) {
                                            Ok(()) => Ok((
                                                DirectApiHttpRequest {
                                                    target,
                                                    auth: build_auth_header(call.runtime, secret),
                                                    body: encoded_body,
                                                    extra_headers: extra_headers_for_runtime(
                                                        call.runtime,
                                                    ),
                                                },
                                                initial_pin,
                                            )),
                                            Err(err) => Err(err),
                                        }
                                    }
                                    Err(err) => Err(err),
                                }
                            }
                        }
                        Err(err) => Err(err),
                    }
                }
            };
            let (http_request, turn_pin) = match pre_dispatch {
                Ok(ready) => ready,
                Err(err) => {
                    release_never_attempted(&self.db, &permit_id);
                    return Err(err);
                }
            };
            if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
                release_never_attempted(&self.db, &permit_id);
                return Err(DirectApiError::new(
                    "direct_api_cancelled",
                    409,
                    "Direct API call cancelled before dispatch",
                ));
            }
            let send_result = match cancel_rx {
                Some(rx) => {
                    tokio::select! {
                        biased;
                        _ = wait_for_cancel_only(rx) => {
                            mark_unknown_outcome(&self.db, &permit_id);
                            return Err(DirectApiError::new(
                                "direct_api_cancelled",
                                409,
                                "Direct API call cancelled after dispatch started",
                            ));
                        }
                        res = self.transport.send(&http_request) => res,
                    }
                }
                None => self.transport.send(&http_request).await,
            };
            let http_response = match send_result {
                Ok(resp) => resp,
                Err(DirectApiTransportError::PreDispatch(err)) => {
                    release_never_attempted(&self.db, &permit_id);
                    return Err(err);
                }
                Err(DirectApiTransportError::PostDispatch(err)) => {
                    mark_unknown_outcome(&self.db, &permit_id);
                    return Err(err);
                }
            };
            let parsed = match parse_response_for_runtime(call.runtime, &http_response) {
                Ok(parsed) => parsed,
                Err(err) => {
                    mark_unknown_outcome(&self.db, &permit_id);
                    return Err(err);
                }
            };
            let settlement = DirectApiSettlement {
                usage: parsed.usage,
                rates,
                thread_id: call.thread_id.clone(),
                project_id: call.project_id.clone(),
                initiator_kind: call.initiator_kind,
            };
            match self.db.settle_direct_api_call(&permit_id, &settlement) {
                Ok(DirectApiSettleOutcome::Settled(_)) => Ok(DirectApiCallOutcome::Executed {
                    response: parsed,
                    turn_pin,
                }),
                Ok(DirectApiSettleOutcome::OverrunLocked(rec)) => {
                    Ok(DirectApiCallOutcome::OverrunLocked(rec))
                }
                Err(err) => {
                    mark_unknown_outcome(&self.db, &permit_id);
                    Err(DirectApiError::from_db(err))
                }
            }
        })
    }
}
