pub use crate::batch2_state::{
    Batch2State, IssuedPairCode, MAX_REMOTE_IMAGE_GRANTS, PAIR_VERIFICATION_VERSION,
    PairExchangeError, PairExchangeInput, PairExchangeOutput, PairExchangeTxError,
    QaNodeGrantScope, hosts_match, is_loopback_bound_host, is_valid_pair_scope,
    normalize_pair_host, normalize_pair_scope, pair_verification_code,
};
pub use crate::features::af_cli::cli as af_cli;
pub use crate::features::af_cli::compositions as af_compositions;
pub use crate::features::af_cli::context::DiagnosticsState;
use crate::features::af_cli::context::{AfHttpContext, AttachViewSource};
pub mod automations_github_qa;
mod empty_project;
pub mod network_mobile_config;
pub mod projects_settings;
pub mod providers_secrets;
pub(crate) mod setup_recovery;
pub mod smalls;
pub mod smalls_history;

use std::path::Path;
use std::sync::Arc;

use af_desk_db::DeskDb;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_batch1::Batch1Context;
use crate::routes_wave0::{HostRuntimeState, json_error_opts};

pub use crate::http_primitives::{
    SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE, VerifiedMobileSession,
    is_valid_mobile_scope,
};

pub struct Batch2Context<'a> {
    pub db: &'a Arc<DeskDb>,
    pub state: &'a Arc<Batch2State>,
    pub server_state: Option<Arc<crate::server::ServerState>>,
    pub tailscale_serve: Option<&'a Arc<crate::tailscale_serve::TailscaleServeManager>>,
    pub ssh_attach: Option<&'a Arc<crate::ssh_attach::SshAttachManager>>,
    pub ingress_mode: &'a crate::auth::IngressMode,
    pub attach_session: Option<&'a crate::auth::VerifiedAttachSession>,
    pub actor: &'a str,
    pub origin: Option<&'a str>,
    pub peer_ip: Option<std::net::IpAddr>,
    pub bearer_token: Option<&'a str>,
    pub tailscale_ingress_host: Option<&'a str>,
    pub tailscale_authenticated: bool,
    pub data_dir: &'a Path,
    pub host_state: &'a HostRuntimeState,
    pub model_discovery: Option<&'a Arc<ModelDiscoveryCache>>,
    pub install_token: &'a str,
    pub version: &'a str,
    pub port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
}

impl<'a> Batch2Context<'a> {
    pub fn as_batch1(&self) -> Batch1Context<'a> {
        self.as_af().as_batch1()
    }

    pub fn as_af(&self) -> AfHttpContext<'a> {
        let server = self.server_state.as_ref();
        AfHttpContext {
            db: self.db,
            actor: self.actor,
            bearer_token: self.bearer_token,
            recall_scope_override: match self.ingress_mode {
                crate::auth::IngressMode::EncryptedRemote { session } => {
                    Some(session.recall_project_scope())
                }
                _ => None,
            },
            data_dir: self.data_dir,
            version: self.version,
            install_token: self.install_token,
            host_state: self.host_state,
            model_discovery: self.model_discovery,
            usage_cache: &self.state.usage_cache,
            setup_status_cache: &self.state.setup_status_cache,
            provider_update: &self.state.provider_update,
            diagnostics: &self.state.diagnostics,
            mobile_tokens: self.state.as_ref(),
            attach_view: server.map(|state| Arc::clone(state) as Arc<dyn AttachViewSource>),
            af_attach: server.and_then(|state| state.af_attach.clone()),
            af_projector: server.and_then(|state| state.af_projector.clone()),
            af_cli_probe: server.map(|state| Arc::clone(&state.af_cli_probe)),
            pty_sessions: server.map(|state| Arc::clone(&state.batch4_state.pty_sessions)),
            session_cleanup: server.map(|state| {
                Arc::clone(&state.batch3_state)
                    as Arc<dyn crate::features::af_cli::context::ProjectArchiveCleanup>
            }),
            publish_credential: server.and_then(|state| state.publish_credential.clone()),
            composition_locks: Arc::clone(&self.state.composition_locks),
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
            raw_query: self.raw_query,
            body: self.body,
        }
    }
}

impl crate::personal_access::InstallOwnerContext for Batch2Context<'_> {
    fn personal_state(&self) -> &Arc<Batch2State> {
        self.state
    }

    fn ingress_mode(&self) -> &crate::auth::IngressMode {
        self.ingress_mode
    }

    fn actor(&self) -> &str {
        self.actor
    }
}

impl AttachViewSource for crate::server::ServerState {
    fn af_attach_read_view(&self) -> Arc<dyn crate::http_primitives::AfAttachReadView> {
        crate::server::ServerState::af_attach_read_view(self)
    }
}

pub fn parse_json_body(
    body: &[u8],
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    crate::http_primitives::parse_json_body_opts(body, ctx.csp_host, ctx.skip_csp)
}

#[cfg(feature = "skills-sync")]
async fn handle_skills_sync_route(
    method: &Method,
    trimmed: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    crate::skills_sync::handle(method, trimmed, ctx).await
}

#[cfg(not(feature = "skills-sync"))]
async fn handle_skills_sync_route(
    _method: &Method,
    _trimmed: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    Some(json_error_opts(
        StatusCode::NOT_FOUND,
        "feature_disabled",
        "skills-sync feature is disabled in this build",
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

pub fn parse_json_body_or_empty_obj(
    body: &[u8],
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    crate::http_primitives::parse_json_body_or_empty_obj_opts(body, ctx.csp_host, ctx.skip_csp)
}

async fn evaluate_policy(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let target = match serde_json::from_slice::<crate::policy_api::Target>(ctx.body) {
        Ok(target) => target,
        Err(err) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &err.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let data_dir = ctx.data_dir.to_path_buf();
    let grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let mode = ctx.host_state.current_mode();
    let direct_api = Arc::clone(&ctx.state.direct_api);
    let keystore = ctx.state.direct_api_keystore();
    let res = crate::routes_batch1::run_db(ctx.db, move |db| {
        let direct_api_probe =
            direct_api.probe_snapshot(Some(db), Some(&data_dir), Some(Arc::clone(&keystore)));
        let direct_api_account_ready = crate::capability::Capability::for_direct_api_runtime(
            &target.provider,
        )
        .is_some_and(|cap| {
            cap.direct_api_runtime_id().is_some_and(|runtime_id| {
                direct_api.is_account_ready(
                    db,
                    &data_dir,
                    runtime_id,
                    target.account_id.as_deref(),
                    Arc::clone(&keystore),
                )
            })
        });
        let direct_api_pricing = direct_api.pricing_catalog();
        crate::policy_api::evaluate_with_direct_api(
            db,
            &data_dir,
            mode,
            grant,
            &target,
            crate::policy_api::DirectApiInputs {
                probe: Some(direct_api_probe),
                account_ready: direct_api_account_ready,
                pricing: Some(direct_api_pricing.as_ref()),
            },
        )
    })
    .await;
    match res {
        Ok(crate::policy_api::Evaluation::Slot(slot)) => crate::routes_wave0::json_response_opts(
            StatusCode::OK,
            &slot,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(crate::policy_api::Evaluation::CapabilityUnavailable(capability, reason)) => {
            crate::capability::unavailable_response(capability, reason, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => crate::routes_batch1::db_error_response(err, &ctx.as_batch1()),
    }
}

pub async fn try_handle_batch2(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let trimmed = decoded_path.strip_prefix("/api")?;

    if trimmed == "/policy/evaluate" && *method == Method::POST {
        return Some(evaluate_policy(ctx).await);
    }
    if trimmed == "/diagnostics/harness" && matches!(*method, Method::GET | Method::HEAD) {
        return Some(crate::turn_budget_diagnostics::handle_http(ctx).await);
    }
    if trimmed.starts_with("/af/")
        && let Some(refusal) =
            crate::features::af_cli::access::refuse(method, trimmed, &ctx.as_af()).await
    {
        return Some(refusal);
    }
    if trimmed == "/af/review" || trimmed.starts_with("/af/review/") {
        return crate::features::af_cli::review::handle(method, trimmed, &ctx.as_af()).await;
    }
    if trimmed == "/af/start" && *method == Method::POST {
        let preflight =
            crate::features::af_cli::review::collect_start_preflight_for_ctx(&ctx.as_af()).await;
        let mut resp = af_cli::handle(method, trimmed, &ctx.as_af()).await?;
        if let Some(pf) = preflight {
            crate::features::af_cli::review::attach_start_preflight_value(pf, &mut resp).await;
        }
        return Some(resp);
    }
    if trimmed == "/af/retro/proposals" || trimmed == "/af/retro/incident-cohort" {
        return crate::self_improvement::handle_af_retro_route(method, trimmed, &ctx.as_af()).await;
    }
    if trimmed.starts_with("/af/") || trimmed == "/af" {
        return af_cli::handle(method, trimmed, &ctx.as_af()).await;
    }
    if let Some(resp) = smalls::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if let Some(resp) = smalls_history::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if trimmed.starts_with("/skills/sync/") {
        return handle_skills_sync_route(method, trimmed, ctx).await;
    }
    if let Some(resp) = crate::starter_issues::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    let material_ctx = crate::project_materials::MaterialRouteContext {
        db: ctx.db,
        actor: ctx.actor,
        bearer_token: ctx.bearer_token,
        data_dir: ctx.data_dir,
        mobile_tokens: ctx.state.as_ref(),
        csp_host: ctx.csp_host,
        skip_csp: ctx.skip_csp,
        raw_query: ctx.raw_query,
    };
    if let Some(resp) = crate::project_materials::handle(method, trimmed, &material_ctx).await {
        return Some(resp);
    }
    if trimmed == "/projects/empty" && *method == Method::POST {
        return Some(empty_project::create(ctx).await);
    }
    let cc_ctx = crate::completion_checks::CompletionChecksContext {
        db: ctx.db,
        data_dir: ctx.data_dir,
        actor: ctx.actor,
        body: ctx.body,
        csp_host: ctx.csp_host,
        skip_csp: ctx.skip_csp,
        session_state: ctx.server_state.as_ref().map(|s| &s.batch3_state.session),
        realtime: ctx.server_state.as_ref().map(|s| &s.batch4_state),
    };
    if let Some(resp) = crate::completion_checks::handle(method, trimmed, &cc_ctx).await {
        if matches!(*method, Method::PUT | Method::DELETE)
            && resp.status().is_success()
            && let Some(raw_pid) = trimmed
                .strip_prefix("/projects/")
                .and_then(|rest| rest.strip_suffix("/completion-checks"))
                .filter(|id| !id.is_empty() && !id.contains('/'))
        {
            let data_dir = ctx.data_dir.to_path_buf();
            let decoded_pid = crate::auth::percent_decode(raw_pid);
            if let Err(err) = crate::http_primitives::run_db(ctx.db, move |db| {
                let mut storage_id = decoded_pid;
                match crate::features::read_api::registry::Registry::aliases(db) {
                    Ok(aliases) => aliases.storage_id(&mut storage_id),
                    Err(err) => {
                        eprintln!("skill evaluation settings invalidation failed (aliases): {err}");
                    }
                }
                crate::skill_evaluation::retire_cli_after_tracked_write(&data_dir, db, &storage_id);
                Ok(())
            })
            .await
            {
                eprintln!("skill evaluation settings invalidation failed ({err})");
            }
        }
        return Some(resp);
    }
    if trimmed == "/projects"
        || trimmed.starts_with("/projects/")
            && !trimmed.contains("/automations")
            && !trimmed.contains("/github")
        || trimmed == "/settings"
        || trimmed == "/settings/feature-status"
        || trimmed == "/shutdown"
        || trimmed == "/files"
        || trimmed == "/files/walkthrough"
    {
        return projects_settings::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/provider-accounts")
        || trimmed.starts_with("/providers")
        || trimmed.starts_with("/setup")
        || trimmed.starts_with("/secrets")
        || trimmed.starts_with("/updates")
    {
        return providers_secrets::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/network")
        || trimmed.starts_with("/auth")
        || trimmed.starts_with("/mobile")
        || trimmed.starts_with("/agent-config")
        || trimmed.ends_with("/agent-config/loaded")
        || trimmed.starts_with("/mcp-marketplace")
        || trimmed == "/mcp/preview"
    {
        return network_mobile_config::handle(method, trimmed, ctx).await;
    }
    if trimmed == "/remote-work"
        || trimmed.starts_with("/remote-work/")
        || trimmed == "/workers"
        || trimmed.starts_with("/workers/")
        || trimmed == "/cloud-web"
        || trimmed.starts_with("/cloud-web/")
        || trimmed == "/qa-node/capabilities"
        || trimmed == "/qa-node/status"
        || trimmed == "/qa-node/leases"
        || trimmed.starts_with("/qa-node/leases/")
        || (trimmed == "/qa-node/heartbeat"
            && matches!(
                ctx.ingress_mode,
                crate::auth::IngressMode::EncryptedRemote { .. }
            )
            && serde_json::from_slice::<serde_json::Value>(ctx.body)
                .is_ok_and(|body| body.get("online").is_some()))
    {
        return crate::remote_work::handle(method, trimmed, ctx).await;
    }
    automations_github_qa::handle(method, trimmed, ctx).await
}
