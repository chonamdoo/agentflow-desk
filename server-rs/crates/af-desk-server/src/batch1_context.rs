use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use crate::capability::ProbeCtx;
use crate::config::HostMode;
use crate::http_primitives::AfAttachReadView;
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_wave0::HostRuntimeState;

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
    pub work_tasks: Option<Arc<dyn crate::session_state::WorkTasksHost>>,
    pub session: Option<&'a crate::session_state::SessionRuntimeState>,
}

pub fn db_error_response(err: DbError, ctx: &Batch1Context<'_>) -> Response<Full<Bytes>> {
    crate::http_primitives::db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)
}
