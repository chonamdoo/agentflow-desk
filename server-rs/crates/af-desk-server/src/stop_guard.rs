use af_desk_db::team_budget::{TEAM_BUDGET_SPENT, TEAM_BUDGET_SPENT_MESSAGE};
use af_desk_db::{DbError, DeskDb};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::{
    AutonomyInput, AutonomyLevel, ElevationGrant, PolicyDecision, PolicyDenyReason, PolicyInput,
    PolicyModelTarget, ProtectedPathInput, StopInput, effective_policy,
};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

pub fn read_estop_fail_closed(db: &DeskDb) -> bool {
    match db.get_estop_state() {
        Ok((active, _, _)) => active,
        Err(_) => true,
    }
}

pub fn enforce_stop_with_input(stop: StopInput) -> Result<(), PolicyDenyReason> {
    let input = PolicyInput {
        stop,
        disabled_providers: Vec::new(),
        target: PolicyModelTarget::AfPinned {
            provider: None,
            model: None,
        },
        protected_paths: ProtectedPathInput::default(),
        autonomy: AutonomyInput {
            requested: AutonomyLevel::ReadOnly,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Full,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        },
        provider_contract: Default::default(),
    };
    match effective_policy(&input) {
        PolicyDecision::Deny(reason) if reason.is_stop_reason() => Err(reason),
        _ => Ok(()),
    }
}

pub fn enforce_stop_policy(
    db: &DeskDb,
    host_mode: HostMode,
    scope_paused: bool,
    project_paused: bool,
) -> Result<(), PolicyDenyReason> {
    enforce_stop_with_input(StopInput {
        host_mode,
        estop: read_estop_fail_closed(db),
        scope_paused,
        project_paused,
    })
}

#[derive(Debug)]
pub enum StopEnforceError {
    Denied(PolicyDenyReason),
    StateUnavailable(DbError),
    TeamBudgetSpent,
}

impl StopEnforceError {
    pub fn http_response(self, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
        match self {
            Self::Denied(reason) => stop_deny_http_response(reason, csp_host, skip_csp),
            Self::TeamBudgetSpent => crate::routes_wave0::json_error_opts(
                StatusCode::CONFLICT,
                TEAM_BUDGET_SPENT,
                TEAM_BUDGET_SPENT_MESSAGE,
                csp_host,
                skip_csp,
            ),
            Self::StateUnavailable(err) => match err {
                DbError::NotFound { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::NOT_FOUND,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::InvalidInput { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::BAD_REQUEST,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::Conflict { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::CONFLICT,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::Forbidden { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::FORBIDDEN,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::ForbiddenForBot {
                    code,
                    message,
                    bot_id,
                } => crate::routes_wave0::json_error_for_bot_opts(
                    StatusCode::FORBIDDEN,
                    code,
                    &message,
                    &bot_id,
                    csp_host,
                    skip_csp,
                ),
                DbError::Gone { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::GONE,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::InsufficientStorage { code, message } => {
                    crate::routes_wave0::json_error_opts(
                        StatusCode::INSUFFICIENT_STORAGE,
                        code,
                        &message,
                        csp_host,
                        skip_csp,
                    )
                }
                DbError::CapabilityUnavailable {
                    capability,
                    reason,
                    message,
                } => crate::capability::unavailable_response_with_message(
                    capability, reason, &message, csp_host, skip_csp,
                ),
                other => {
                    log_stop_state_unavailable(&other);
                    crate::routes_wave0::json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "database_error",
                        STOP_STATE_UNAVAILABLE_MESSAGE,
                        csp_host,
                        skip_csp,
                    )
                }
            },
        }
    }

    pub fn code(&self, unavailable_code: &'static str) -> &'static str {
        match self {
            Self::Denied(reason) => reason.as_str(),
            Self::StateUnavailable(_) => unavailable_code,
            Self::TeamBudgetSpent => TEAM_BUDGET_SPENT,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Denied(reason) => stop_deny_message(*reason).to_string(),
            Self::TeamBudgetSpent => TEAM_BUDGET_SPENT_MESSAGE.to_string(),
            Self::StateUnavailable(err) => {
                log_stop_state_unavailable(err);
                STOP_STATE_UNAVAILABLE_MESSAGE.to_string()
            }
        }
    }
}

pub const STOP_STATE_UNAVAILABLE_MESSAGE: &str = "Stop policy state unavailable.";

pub fn log_stop_state_unavailable(err: &DbError) {
    eprintln!("policy_shadow: stop policy state unavailable: {err}");
}

pub fn enforce_stop_run_db_result(
    res: Result<Result<(), PolicyDenyReason>, DbError>,
) -> Result<(), StopEnforceError> {
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(reason)) => Err(StopEnforceError::Denied(reason)),
        Err(err) => Err(StopEnforceError::StateUnavailable(err)),
    }
}

pub const fn stop_deny_message(reason: PolicyDenyReason) -> &'static str {
    match reason {
        PolicyDenyReason::HostBootHold => {
            "Host is in boot-hold mode; resume the host before starting new work."
        }
        PolicyDenyReason::EstopActive => "Nara emergency stop is active.",
        PolicyDenyReason::ScopePaused => "Execution scope is paused.",
        PolicyDenyReason::ProjectPaused => "Project execution scope is paused.",
        PolicyDenyReason::ProviderDisabled => "Provider is disabled.",
        PolicyDenyReason::CredentialForwardingForbidden => {
            "The selected account belongs to a different provider; credentials are not forwarded."
        }
        PolicyDenyReason::CompletionSpoofingForbidden => {
            "The provider contract would let a provider signal mark work complete."
        }
        PolicyDenyReason::PermissionEscalationDenied => {
            "The requested parent does not own this child execution."
        }
        PolicyDenyReason::ProviderContractUnsupported => {
            "The provider is not registered with a conforming contract for this execution."
        }
        PolicyDenyReason::ModelNotAllowed => "Model is not allowed.",
        PolicyDenyReason::AccountUnavailable => "Account is unavailable.",
        PolicyDenyReason::ProtectedPath => {
            "이 폴더에서는 실행할 수 없어요. 보호하는 폴더이거나 실제 위치를 확인할 수 없는 폴더예요. 보통 경로로 프로젝트 폴더를 다시 골라 주세요."
        }
        PolicyDenyReason::ReadOnlyUnavailable => {
            "The provider does not support read-only execution."
        }
        PolicyDenyReason::OwnerAutonomyCapReadOnly => {
            "Owner autonomy cap is set to read_only (settings.autonomy.ownerCap); coding af start is blocked. Raise settings.autonomy.ownerCap to supervised or higher to start coding runs."
        }
    }
}

pub fn stop_deny_http_response(
    reason: PolicyDenyReason,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let status = reason
        .http_status()
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::CONFLICT);
    crate::routes_wave0::json_error_opts(
        status,
        reason.as_str(),
        stop_deny_message(reason),
        csp_host,
        skip_csp,
    )
}
