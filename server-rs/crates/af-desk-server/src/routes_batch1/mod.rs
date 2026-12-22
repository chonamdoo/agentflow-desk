pub use crate::features::read_api::decision_metrics;
pub use crate::features::read_api::inbox_search;
pub use crate::features::read_api::projects;
pub use crate::features::read_api::sessions;
pub use crate::features::read_api::snapshot;
pub use crate::features::read_api::system_fs;
pub use crate::features::read_api::usage;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use af_desk_db::{DbError, DeskDb, InboxItemRecord};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;

use crate::capability::ProbeCtx;
use crate::config::HostMode;
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_wave0::{HostRuntimeState, json_error_for_bot_opts, json_error_opts};

pub const AF_INBOX_ID_PREFIX: &str = "af:";

pub trait AfAttachReadView: Send + Sync {
    fn attach_state(&self) -> serde_json::Value;
    fn computed_inbox(&self, project_id: Option<&str>) -> Vec<InboxItemRecord>;
    fn versioned_inbox(&self) -> (Vec<InboxItemRecord>, serde_json::Value);
}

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
    pub(crate) work_tasks: Option<Arc<crate::orchestration::pm_work::WorkTasks>>,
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

pub fn parse_query_map(raw_query: Option<&str>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(q) = raw_query else {
        return map;
    };
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        map.insert(k.into_owned(), v.into_owned());
    }
    map
}

pub fn db_error_response(err: DbError, ctx: &Batch1Context<'_>) -> Response<Full<Bytes>> {
    match err {
        DbError::NotFound { code, message } => json_error_opts(
            StatusCode::NOT_FOUND,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        DbError::InvalidInput { code, message } => json_error_opts(
            StatusCode::BAD_REQUEST,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        DbError::Conflict { code, message } if code == "worktree_inspection_failed" => {
            json_error_opts(
                StatusCode::SERVICE_UNAVAILABLE,
                code,
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        DbError::Conflict { code, message } => json_error_opts(
            StatusCode::CONFLICT,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        DbError::Forbidden { code, message } => json_error_opts(
            StatusCode::FORBIDDEN,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        DbError::ForbiddenForBot {
            code,
            message,
            bot_id,
        } => json_error_for_bot_opts(
            StatusCode::FORBIDDEN,
            code,
            &message,
            &bot_id,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        DbError::Gone { code, message } => {
            json_error_opts(StatusCode::GONE, code, &message, ctx.csp_host, ctx.skip_csp)
        }
        DbError::InsufficientStorage { code, message } => json_error_opts(
            StatusCode::INSUFFICIENT_STORAGE,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        DbError::CapabilityUnavailable {
            capability,
            reason,
            message,
        } => crate::capability::unavailable_response_with_message(
            capability,
            reason,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        other => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database_error",
            &other.to_string(),
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

pub async fn run_db<T, F>(db: &Arc<DeskDb>, f: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce(&DeskDb) -> Result<T, DbError> + Send + 'static,
{
    let db_clone = Arc::clone(db);
    tokio::task::spawn_blocking(move || f(&db_clone))
        .await
        .map_err(|err| DbError::Io(std::io::Error::other(err.to_string())))?
}

pub fn resolve_contained_path(root: &Path, rel: &str) -> Result<PathBuf, (&'static str, String)> {
    let canon_root = fs::canonicalize(root).map_err(|_| {
        (
            "folder_not_found",
            format!("Folder not found: {}", root.display()),
        )
    })?;
    let rel_path = Path::new(rel.trim_start_matches(['/', '\\']));
    let mut joined = canon_root.clone();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(("invalid_path", "Path escapes root directory".to_string()));
            }
        }
    }
    if joined.exists() {
        let canon_target = fs::canonicalize(&joined)
            .map_err(|_| ("file_not_found", "No such file".to_string()))?;
        if !canon_target.starts_with(&canon_root) {
            return Err(("invalid_path", "Path escapes root directory".to_string()));
        }
        Ok(canon_target)
    } else {
        Ok(joined)
    }
}
