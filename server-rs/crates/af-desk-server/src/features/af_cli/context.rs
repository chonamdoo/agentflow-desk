use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use af_desk_db::DeskDb;
use serde_json::Value;

use crate::account_auth_runtime::UsageQueryCache;
use crate::batch1_context::Batch1Context;
use crate::capability::ProbeCtx;
use crate::features::af_cli::attach::AfAttachSupervisor;
use crate::features::af_cli::cli_capabilities::AfCliCapabilityProbe;
use crate::features::af_cli::projector::AfProjector;
use crate::http_primitives::{AfAttachReadView, VerifiedMobileSession};
use crate::model_discovery::ModelDiscoveryCache;
use crate::provider_update::ProviderUpdateManager;
use crate::publish_credential::PublishCredentialHandle;
use crate::routes_wave0::HostRuntimeState;
use crate::setup_status::SetupStatusCache;

pub trait AttachViewSource: Send + Sync {
    fn af_attach_read_view(&self) -> Arc<dyn AfAttachReadView>;
}

pub trait MobileTokenVerifier: Send + Sync {
    fn verify_cds_token(&self, token: &str) -> Option<VerifiedMobileSession>;
}

pub type ProjectArchiveCleanupFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>;

pub trait ProjectArchiveCleanup: Send + Sync {
    fn cleanup_archived_project<'a>(
        &'a self,
        db: Arc<DeskDb>,
        project_id: String,
        pre_sids: Vec<String>,
    ) -> ProjectArchiveCleanupFuture<'a>;
}

pub async fn archive_project_and_cleanup(
    db: &Arc<DeskDb>,
    project_id: &str,
    cleanup: Option<Arc<dyn ProjectArchiveCleanup>>,
    on_archived: Option<Box<dyn FnOnce() + Send>>,
) -> Result<(), af_desk_db::DbError> {
    let db = Arc::clone(db);
    let project_id = project_id.to_owned();
    let work = tokio::spawn(async move {
        let pid_pre = project_id.clone();
        let pre_sids = match crate::http_primitives::run_db(&db, move |db| {
            Ok(db
                .list_sessions(Some(&pid_pre), None, None, true)?
                .into_iter()
                .map(|s| s.id)
                .collect::<Vec<_>>())
        })
        .await
        {
            Ok(ids) => ids,
            Err(err) => {
                eprintln!("project archive: failed to pre-list sessions for {project_id}: {err}");
                Vec::new()
            }
        };
        let pid_arch = project_id.clone();
        crate::http_primitives::run_db(&db, move |db| db.archive_project(&pid_arch)).await?;
        if let Some(cb) = on_archived {
            cb();
        }
        if let Some(hook) = cleanup {
            hook.cleanup_archived_project(Arc::clone(&db), project_id, pre_sids)
                .await;
        }
        Ok(())
    });
    work.await
        .map_err(|err| af_desk_db::DbError::Io(std::io::Error::other(err.to_string())))?
}

#[derive(Default)]
pub struct DiagnosticsState {
    pub enabled: bool,
    pub traces: Vec<Value>,
}

pub struct AfHttpContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub actor: &'a str,
    pub bearer_token: Option<&'a str>,
    pub recall_scope_override: Option<crate::recall_scope::RecallProjectScope>,
    pub data_dir: &'a Path,
    pub version: &'a str,
    pub install_token: &'a str,
    pub host_state: &'a HostRuntimeState,
    pub model_discovery: Option<&'a Arc<ModelDiscoveryCache>>,
    pub usage_cache: &'a Arc<UsageQueryCache>,
    pub setup_status_cache: &'a Arc<SetupStatusCache>,
    pub provider_update: &'a Arc<ProviderUpdateManager>,
    pub diagnostics: &'a Mutex<DiagnosticsState>,
    pub mobile_tokens: &'a dyn MobileTokenVerifier,
    pub attach_view: Option<Arc<dyn AttachViewSource>>,
    pub af_attach: Option<Arc<AfAttachSupervisor>>,
    pub af_projector: Option<Arc<AfProjector>>,
    pub af_cli_probe: Option<Arc<AfCliCapabilityProbe>>,
    pub pty_sessions: Option<Arc<crate::pty_registry::PtySessionRegistry>>,
    pub session_cleanup: Option<Arc<dyn ProjectArchiveCleanup>>,
    pub publish_credential: Option<Arc<PublishCredentialHandle>>,
    pub composition_locks: Arc<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
}

impl<'a> AfHttpContext<'a> {
    pub fn composition_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .composition_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = guard.get(key).and_then(Weak::upgrade) {
            return existing;
        }
        let created = Arc::new(tokio::sync::Mutex::new(()));
        guard.insert(key.to_string(), Arc::downgrade(&created));
        created
    }

    pub fn as_batch1(&self) -> Batch1Context<'a> {
        Batch1Context {
            grant: crate::policy_shadow::elevation_grant_for_actor(self.actor),
            actor: self.actor,
            db: self.db,
            af_attach: self
                .attach_view
                .as_ref()
                .map(|source| source.af_attach_read_view()),
            data_dir: self.data_dir,
            version: self.version,
            started_at: Instant::now(),
            host_state: self.host_state,
            model_discovery: self.model_discovery,
            usage_cache: Some(self.usage_cache),
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
            host_mode: self.host_state.current_mode(),
            raw_query: self.raw_query,
            capability_probe: ProbeCtx::default(),
            recall_scope: match self.recall_scope_override.clone() {
                Some(scope) => Ok(scope),
                None => crate::approved_recall::recall_scope_for_bearer(
                    self.actor,
                    self.bearer_token,
                    |token| self.mobile_tokens.verify_cds_token(token),
                ),
            },
            subagent_control: None,
            work_tasks: None,
            session: None,
        }
    }
}
