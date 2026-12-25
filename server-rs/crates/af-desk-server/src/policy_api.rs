use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use af_desk_db::{DbError, DeskDb, settings};
use af_policy::{
    AutonomyLevel, ElevationGrant, HostMode, ModelResolutionInput, PolicyDecision,
    PolicyDenyReason, PolicyModelTarget, StopInput,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::capability::{self, Capability, Reason};
use crate::features::read_api::registry::Registry;
use crate::policy_shadow::{self, ExecutionAutonomyKind, ProviderPolicyStopParams};
use crate::providers::SupportedProvider;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Surface {
    Session,
    Bot,
    Room,
    Automation,
    Workflow,
    Swarm,
}

impl Surface {
    const ALL: [Self; 6] = [
        Self::Session,
        Self::Bot,
        Self::Room,
        Self::Automation,
        Self::Workflow,
        Self::Swarm,
    ];

    fn autonomy_kind(self) -> ExecutionAutonomyKind {
        match self {
            Self::Session => ExecutionAutonomyKind::SessionTurn,
            Self::Bot => ExecutionAutonomyKind::BotTurn,
            Self::Room => ExecutionAutonomyKind::RoomTurn,
            Self::Automation => ExecutionAutonomyKind::Automation,
            Self::Workflow => ExecutionAutonomyKind::WorkflowStep,
            Self::Swarm => ExecutionAutonomyKind::RoleWake,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Target {
    pub(crate) provider: String,
    surface: Surface,
    model: Option<String>,
    pub(crate) account_id: Option<String>,
    autonomy: Option<String>,
    project_id: Option<String>,
    write_target: Option<PathBuf>,
    cwd: Option<PathBuf>,
    worktree_path: Option<PathBuf>,
    role: Option<String>,
    parent_session_id: Option<String>,
    plan_mode: Option<bool>,
    automation_id: Option<String>,
}

pub(crate) enum Evaluation {
    Slot(Value),
    CapabilityUnavailable(Capability, Reason),
}

enum Runtime {
    Installed(SupportedProvider),
    DirectApi(Capability),
}

impl Runtime {
    fn resolve(raw: &str) -> Result<Self, DbError> {
        if let Ok(provider) = SupportedProvider::from_id(raw) {
            return Ok(Self::Installed(provider));
        }
        if let Some(capability) = Capability::for_direct_api_runtime(raw) {
            return Ok(Self::DirectApi(capability));
        }
        Err(DbError::InvalidInput {
            code: "unknown_provider",
            message: "Unknown provider".into(),
        })
    }

    fn id(&self) -> &'static str {
        match self {
            Self::Installed(provider) => provider.id(),
            Self::DirectApi(capability) => capability.direct_api_runtime_id().unwrap_or_default(),
        }
    }

    fn provider_contract_input(
        &self,
        db: &DeskDb,
        account: Option<&str>,
    ) -> af_policy::ProviderContractInput {
        match self {
            Self::Installed(provider) => {
                policy_shadow::provider_contract_input_on_db(db, provider.id(), account)
            }
            Self::DirectApi(_) => af_policy::ProviderContractInput::default(),
        }
    }

    fn model_target(
        &self,
        read_only_support: &[bool],
    ) -> fn(ModelResolutionInput) -> PolicyModelTarget {
        match self {
            Self::Installed(provider) if read_only_support[provider.ordinal()] => {
                PolicyModelTarget::Provider
            }
            Self::DirectApi(_) => PolicyModelTarget::Provider,
            _ => PolicyModelTarget::ProviderWithoutReadOnly,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct DirectApiInputs<'a> {
    pub(crate) probe: Option<capability::DirectApiCapabilityProbe>,
    pub(crate) account_ready: bool,
    pub(crate) pricing: Option<&'a dyn crate::direct_api::DirectApiPricingCatalog>,
}

struct Context<'a> {
    db: &'a DeskDb,
    data_dir: &'a Path,
    settings: &'a Value,
    read_only_support: [bool; SupportedProvider::ALL.len()],
    stop: StopInput,
    grant: ElevationGrant,
    direct_api: DirectApiInputs<'a>,
}

impl Context<'_> {
    fn evaluate(&self, target: &Target) -> Result<Evaluation, DbError> {
        let runtime = Runtime::resolve(&target.provider)?;
        let mut body = serde_json::to_value(target)?;
        let project_id = target
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        body["projectId"] = json!(project_id);
        let automation = if let Some(id) = target.automation_id.as_deref() {
            if target.surface != Surface::Automation {
                return Err(DbError::InvalidInput {
                    code: "invalid_request",
                    message: "automationId requires the automation surface".into(),
                });
            }
            let auto = self.db.get_automation(id)?;
            body["projectId"] = json!(crate::automation_engine::resolve_effective_project_id(
                self.db, &auto, project_id
            ));
            for key in ["model", "accountId"] {
                if body[key].is_null() {
                    body[key] = auto.action[key].clone();
                }
            }
            Some(auto)
        } else {
            None
        };
        if let Value::String(id) = &mut body["projectId"] {
            Registry::aliases(self.db)?.storage_id(id);
        }
        let project_id = body["projectId"].as_str();
        let requested = target
            .autonomy
            .as_deref()
            .map(|raw| {
                AutonomyLevel::from_str_lossy(Some(raw)).ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_autonomy",
                    message: "Unknown autonomy level".into(),
                })
            })
            .transpose()?;
        let default_role = if target.surface == Surface::Session && project_id.is_some() {
            "pm"
        } else {
            "worker"
        };
        let role = target
            .role
            .as_deref()
            .map(str::trim)
            .filter(|role| !role.is_empty())
            .unwrap_or(default_role);
        if target.surface == Surface::Session && matches!(runtime, Runtime::Installed(_)) {
            body = settings::resolve_session_body_from_settings(
                self.db,
                self.settings,
                &[],
                role,
                project_id,
                None,
                &body,
            )?;
        }
        let (mut autonomy, _) = policy_shadow::build_session_body_autonomy_input(
            self.db,
            self.settings,
            &body,
            role,
            self.grant,
            None,
        );
        if target.surface != Surface::Session {
            let defaults = if let Some(auto) = automation.as_ref() {
                policy_shadow::build_automation_autonomy_input(
                    self.db,
                    self.settings,
                    auto,
                    self.grant,
                    runtime.id(),
                    body["model"].as_str(),
                )
                .0
            } else {
                policy_shadow::autonomy_input_for_kind(
                    target.surface.autonomy_kind(),
                    self.settings,
                    self.grant,
                    false,
                )
            };
            autonomy.requested = requested.unwrap_or(defaults.requested);
            autonomy.shape_cap = autonomy.shape_cap.min(autonomy.requested);
            autonomy.attended = defaults.attended;
            autonomy.grant = defaults.grant;
        }
        let project_id = body["projectId"].take();
        let mut write_targets =
            policy_shadow::resolve_session_body_write_targets_on_db(self.db, &body, &autonomy);
        if let Some(id) = project_id.as_str()
            && af_policy::effective_autonomy(&autonomy).0 != AutonomyLevel::ReadOnly
        {
            let project = self.db.get_project(id)?;
            write_targets.push_path(project.path.into());
        }
        if let Some(path) = &target.write_target {
            write_targets.push_path(path.clone());
        }
        let stop = StopInput {
            scope_paused: matches!(target.surface, Surface::Automation)
                && policy_shadow::read_automations_globally_paused(self.settings),
            project_paused: match (target.surface, project_id.as_str()) {
                (Surface::Automation, Some(id)) => self
                    .db
                    .automation_project_pause_for_target(target.automation_id.as_deref(), id)?,
                _ => false,
            },
            ..self.stop
        };
        let model_target = runtime.model_target(&self.read_only_support);
        let requested_account = match runtime {
            Runtime::Installed(_) => {
                policy_shadow::precheck_account(self.db, runtime.id(), body["accountId"].as_str())
            }
            Runtime::DirectApi(_) => body["accountId"].as_str(),
        };
        let account_ready = match runtime {
            Runtime::Installed(_) => policy_shadow::is_requested_account_ready_on_db(
                self.db,
                runtime.id(),
                requested_account,
            )?,
            Runtime::DirectApi(_) => self.direct_api.account_ready,
        };
        let input = policy_shadow::provider_policy_input(
            self.settings,
            ProviderPolicyStopParams {
                provider_contract: runtime
                    .provider_contract_input(self.db, body["accountId"].as_str()),
                stop,
                data_dir: self.data_dir,
                requested_provider: runtime.id(),
                requested_model: body["model"].as_str(),
                requested_account,
                account_ready,
                backup_accounts: Vec::new(),
                write_targets,
                autonomy,
            },
            model_target,
        );
        let decision = af_policy::effective_policy(&input);
        if let Runtime::DirectApi(capability) = runtime {
            if let PolicyDecision::Deny(
                deny @ (PolicyDenyReason::HostBootHold
                | PolicyDenyReason::EstopActive
                | PolicyDenyReason::ScopePaused
                | PolicyDenyReason::ProjectPaused
                | PolicyDenyReason::ProviderDisabled),
            ) = decision
            {
                return Ok(Evaluation::Slot(deny_slot(deny)));
            }
            let probe = match self.direct_api.probe {
                Some(data) => capability::ProbeCtx::default().with_direct_api(data),
                None => capability::ProbeCtx::default(),
            };
            if let capability::State::Unavailable(reason) =
                capability::capability_state(capability, &probe)
            {
                return Ok(Evaluation::CapabilityUnavailable(capability, reason));
            }
            if target.surface != Surface::Bot || self.grant != ElevationGrant::Owner {
                return Ok(Evaluation::Slot(json!({
                    "allowed": false,
                    "code": "direct_api_owner_only_required",
                    "reason": "Direct API runtimes are restricted to interactive owner chat.",
                    "effectiveAutonomy": null
                })));
            }
            let runtime_id = capability.direct_api_runtime_id().unwrap_or_default();
            if !af_desk_db::direct_api_binding::direct_api_host_allowed(
                Some(self.data_dir),
                runtime_id,
            ) {
                return Ok(Evaluation::Slot(json!({
                    "allowed": false,
                    "code": af_desk_db::direct_api_binding::DIRECT_API_HOST_NOT_ALLOWED,
                    "reason": "Direct API runtime host is not in providers.httpEndpointHosts",
                    "effectiveAutonomy": null
                })));
            }
            let model_clean = body["model"]
                .as_str()
                .map(str::trim)
                .filter(|m| !m.is_empty());
            if model_clean.is_none_or(|m| m.eq_ignore_ascii_case("default")) {
                return Ok(Evaluation::Slot(json!({
                    "allowed": false,
                    "code": af_desk_db::direct_api_binding::DIRECT_MODEL_REQUIRED,
                    "reason": "Direct API calls require an explicit model",
                    "effectiveAutonomy": null
                })));
            }
            if matches!(decision, PolicyDecision::Allow { .. })
                && let Some(model) = model_clean
            {
                use crate::direct_api::DirectApiErrorDetails as _;
                let pricing_err = match (
                    crate::direct_api::DirectApiRuntime::from_harness(runtime_id),
                    self.direct_api.pricing,
                ) {
                    (Some(rt), Some(catalog)) => {
                        crate::direct_api::pricing::lookup_verified_rates(catalog, rt, model).err()
                    }
                    _ => Some(crate::direct_api::pricing::pricing_unavailable(
                        "No verified pricing rates for runtime/model",
                    )),
                };
                if let Some(err) = pricing_err {
                    return Ok(Evaluation::Slot(json!({
                        "allowed": false,
                        "code": err.code(),
                        "reason": err.message(),
                        "effectiveAutonomy": null
                    })));
                }
            }
        }
        Ok(Evaluation::Slot(match decision {
            PolicyDecision::Allow { autonomy, .. } => {
                json!({"allowed": true, "code": null, "reason": null, "effectiveAutonomy": autonomy.as_str()})
            }
            PolicyDecision::Deny(reason) => deny_slot(reason),
        }))
    }
}

fn deny_slot(reason: PolicyDenyReason) -> Value {
    json!({"allowed": false, "code": reason.as_str(), "reason": policy_shadow::stop_deny_message(reason), "effectiveAutonomy": null})
}

fn context<'a>(
    db: &'a DeskDb,
    data_dir: &'a Path,
    settings: &'a Value,
    mode: HostMode,
    grant: ElevationGrant,
    direct_api: DirectApiInputs<'a>,
) -> Context<'a> {
    Context {
        db,
        data_dir,
        settings,
        read_only_support: SupportedProvider::ALL.map(|provider| {
            let probe = crate::capability::ProbeCtx::default().with_settings(settings);
            crate::providers::read_only_supported_for_lock(crate::providers::lock_state_for_probe(
                provider.descriptor().capabilities.read_only,
                &probe,
            ))
        }),
        stop: StopInput {
            host_mode: mode,
            estop: policy_shadow::read_estop_fail_closed(db),
            ..StopInput::default()
        },
        grant,
        direct_api,
    }
}

pub(crate) fn execution_matrix(
    db: &DeskDb,
    data_dir: &Path,
    settings: &Value,
    mode: HostMode,
    grant: ElevationGrant,
) -> Result<Value, DbError> {
    let ctx = context(
        db,
        data_dir,
        settings,
        mode,
        grant,
        DirectApiInputs::default(),
    );
    let mut matrix = BTreeMap::new();
    for provider in SupportedProvider::ALL {
        let id = provider.descriptor().id;
        let mut slots = BTreeMap::new();
        for surface in Surface::ALL {
            let target = Target {
                provider: id.into(),
                surface,
                model: None,
                account_id: None,
                autonomy: None,
                project_id: None,
                write_target: None,
                cwd: None,
                worktree_path: None,
                role: None,
                parent_session_id: None,
                plan_mode: None,
                automation_id: None,
            };
            if let Evaluation::Slot(slot) = ctx.evaluate(&target)? {
                slots.insert(surface, slot);
            }
        }
        matrix.insert(id, slots);
    }
    Ok(serde_json::to_value(matrix)?)
}

pub(crate) fn evaluate_with_direct_api(
    db: &DeskDb,
    data_dir: &Path,
    mode: HostMode,
    grant: ElevationGrant,
    target: &Target,
    direct_api: DirectApiInputs<'_>,
) -> Result<Evaluation, DbError> {
    let settings = settings::try_read_settings_json(data_dir)?;
    context(db, data_dir, &settings, mode, grant, direct_api).evaluate(target)
}
