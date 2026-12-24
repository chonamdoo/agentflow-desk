pub use crate::features::read_api::decision_metrics;
pub use crate::features::read_api::inbox_search;
pub use crate::features::read_api::projects;
pub use crate::features::read_api::sessions;
pub use crate::features::read_api::snapshot;
pub use crate::features::read_api::system_fs;
pub use crate::features::read_api::usage;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::Method;
use http_body_util::Full;
use hyper::Response;

use crate::capability::ProbeCtx;
use crate::config::HostMode;
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_wave0::HostRuntimeState;

pub use crate::http_primitives::{
    AF_INBOX_ID_PREFIX, AfAttachReadView, parse_query_map, resolve_contained_path, run_db,
};

pub struct Batch1Context<'a> {
    pub grant: af_policy::ElevationGrant,
    pub actor: &'a str,
    pub db: &'a Arc<DeskDb>,
    pub af_attach: Option<Arc<dyn AfAttachReadView>>,
    pub data_dir: &'a Path,
    pub version: &'a str,
    pub started_at: Instant,
    pub host_state: &'a HostRuntimeState,
    pub model_discovery: Option<&'a Arc<ModelDiscoveryCache>>,
    pub usage_cache: Option<&'a Arc<crate::account_auth_runtime::UsageQueryCache>>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub host_mode: HostMode,
    pub raw_query: Option<&'a str>,
    pub capability_probe: ProbeCtx<'a>,
    pub recall_scope: crate::approved_recall::RecallScope,
    pub subagent_control: Option<crate::subagent_control::HttpSubagentControl>,
}

pub async fn try_handle_batch1(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch1Context<'_>,
    setup: &std::sync::Arc<crate::setup_status::SetupStatusCache>,
) -> Option<Response<Full<Bytes>>> {
    if !matches!(*method, Method::GET | Method::HEAD) {
        return None;
    }

    let trimmed = decoded_path.strip_prefix("/api")?;
    if trimmed == "/snapshot"
        || trimmed == "/activity"
        || trimmed == "/af/state"
        || trimmed == "/settings"
    {
        return snapshot::handle(trimmed, ctx).await;
    }
    if trimmed == "/commands" {
        return Some(projects::handle_global_commands(ctx).await);
    }
    if trimmed == "/projects" || trimmed.starts_with("/projects/") {
        return projects::handle(trimmed, ctx).await;
    }
    if trimmed == "/sessions" || trimmed.starts_with("/sessions/") {
        return sessions::handle(trimmed, ctx).await;
    }
    if trimmed == "/inbox" || trimmed.starts_with("/inbox/") || trimmed == "/search/transcripts" {
        return inbox_search::handle(trimmed, ctx).await;
    }
    if trimmed.starts_with("/usage/") {
        return usage::handle(trimmed, ctx, setup).await;
    }
    if trimmed == "/decision-metrics/summary" {
        return decision_metrics::handle(trimmed, ctx).await;
    }
    if trimmed == "/recall/audit" {
        return Some(crate::conversation_recall::handle_list_recall_audit(ctx).await);
    }
    system_fs::handle(trimmed, ctx).await
}

pub fn db_error_response(err: DbError, ctx: &Batch1Context<'_>) -> Response<Full<Bytes>> {
    crate::http_primitives::db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)
}
