use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use af_desk_db::{DeskDb, InboxItemRecord};
use bytes::{Buf, Bytes};
use http::header::{
    AUTHORIZATION, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, HOST, ORIGIN, SET_COOKIE,
    TRANSFER_ENCODING,
};
use http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode, Uri, Version};
use http_body_util::{BodyStream, Full, StreamBody};
use hyper::body::{Body, Incoming};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf, WriteHalf};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

use crate::auth::{
    AuthConfig, AuthDecision, AuthVerifiers, IngressMode, VerifiedAttachSession,
    authorize_request_with_mode, authorize_request_with_verifiers_and_mode, decode_hono_path,
    first_host_header, forbidden_network_response, has_upgrade_header,
    has_valid_cds_bearer_for_host, is_loopback_ip, joined_host_header, resolve_pathname,
};
use crate::body_limit::{
    ATTACHMENT_API_BODY_LIMIT_BYTES, MCP_BODY_LIMIT_BYTES, is_mcp_path,
    is_qa_artifact_upload_route, resolve_api_body_limit,
};
use crate::boot_hold::{
    StartupPlan, StartupStep, boot_hold_response, is_boot_hold_blocked_start_path,
};
use crate::capability::{self, ProbeCtx};
use crate::computer_use::ComputerUseManager;
use crate::config::{Config, HostMode};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::factory::af_port::AfInvokerPort;
use crate::factory::github_gh::GhCli;
#[cfg(any(test, feature = "test-support"))]
use crate::factory::loop_task::NoopInboxPort;
use crate::factory::loop_task::{DbInboxPort, FactoryLoopConfig, FactoryPorts, FactorySupervisor};
use crate::factory::ports::SystemClock;
use crate::features::af_cli::attach::{AfAttachConfig, AfAttachSupervisor};
use crate::features::af_cli::attach_inbox::{AfAttachRead, spawn_af_inbox_broadcaster};
use crate::features::af_cli::cli_capabilities::AfCliCapabilityProbe;
use crate::features::af_cli::periodic_reconcile::PeriodicReconcile;
use crate::features::af_cli::pr_observer::{PrObserver, spawn_pr_observer};
use crate::features::af_cli::projector::{
    AfProjector, refresh_projection_once_for_publish_startup,
};
use crate::features::browser_live::LiveBrowserManager;
use crate::hill_climb_runs::{HillClimbContext, try_handle_hill_climb_runs};
use crate::http1::{
    BoxBody, ChunkSizeTracker, ChunkSizeWatch, HEADER_READ_TIMEOUT, MAX_HEADER_BYTES, MAX_HEADERS,
    PreResponse1xx, boxed_response, drain_early_body, drain_early_body_bytes, drain_get_head_body,
    empty_boxed_response, empty_status_response, has_unsupported_transfer_encoding,
    is_valid_http_host, parse_content_length_header, payload_too_large_response, read_bounded_body,
};
use crate::lock::DeskServerLock;
use crate::lsp_manager::{
    LspManager,
    routes::{LspRouteContext, try_handle_lsp_with_query},
};
use crate::model_discovery::{
    ModelDiscoveryCache, ModelsDiscoveredEnroller, ProvidersUpdatedNotifier,
};
use crate::oncall_repro::{OncallReproContext, is_oncall_repro_disabled, try_handle_oncall_repro};
use crate::proxy::{
    ForwardOutcome, ProxyForwardOpts, UpstreamTarget, WsTunnel, WsUpgradeOpts,
    forward_request_outcome, forward_websocket_upgrade, is_websocket_upgrade, not_found_response,
};
use crate::publish_credential::{
    PublishCredentialHandle, PublishCredentialOptions, collect_db_forbidden_roots,
    collect_projection_forbidden_roots, load_publish_credential,
};
use crate::qa_browser::QaBrowserManager;
use crate::routes_batch1::{AfAttachReadView, Batch1Context, try_handle_batch1};
use crate::routes_batch2::automations_github_qa::{QaContext, handle_local_qa};
use crate::routes_batch2::{Batch2Context, Batch2State, try_handle_batch2};
use crate::routes_batch3::work_tasks::stop_before_project_removal;
use crate::routes_batch3::{Batch3Context, Batch3State, try_handle_batch3_with_headers};
use crate::routes_batch4::{
    Batch4HttpContext, Batch4HttpOutcome, Batch4WsParams, NativeWsFuture, ReadyzContext,
    handle_readyz, try_handle_batch4_http, try_handle_batch4_ws,
};
use crate::routes_wave0::{
    HostRuntimeState, ResumeHandler, Wave0Context, command_resume_handler, json_error_opts,
    try_handle_wave0,
};
use crate::shadow_log::ShadowLogger;
use crate::ssh_attach::SshAttachManager;
use crate::static_web::{WellKnownContext, try_handle_static_web, try_handle_well_known};
use crate::tailscale_serve::{DEFAULT_RESTORE_RETRY_DELAYS, TailscaleServeManager};

const RESUME_SHUTDOWN_DELAY: Duration = Duration::from_millis(50);
const DRAIN_CONNECTIONS_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PIPELINED_READAHEAD: usize = 256 * 1024;
pub const MAX_CONCURRENT_CONNECTIONS: usize = 512;
static SERVER_JSON_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(feature = "skills-sync")]
type TrustAnchorsArg = af_skills_sync::TrustAnchors;
#[cfg(not(feature = "skills-sync"))]
struct DisabledTrustAnchors;
#[cfg(not(feature = "skills-sync"))]
type TrustAnchorsArg = DisabledTrustAnchors;

fn default_trust_anchors() -> TrustAnchorsArg {
    #[cfg(feature = "skills-sync")]
    {
        af_skills_sync::TrustAnchors::compiled()
    }
    #[cfg(not(feature = "skills-sync"))]
    {
        DisabledTrustAnchors
    }
}

#[derive(Clone, Copy)]
struct BoundListenAddr {
    ip: Option<IpAddr>,
    port: u16,
}

fn format_local_mcp_host(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(addr) if addr.is_unspecified() => "127.0.0.1".to_string(),
        IpAddr::V4(addr) => addr.to_string(),
        IpAddr::V6(addr) if addr.is_unspecified() => "[::1]".to_string(),
        IpAddr::V6(addr) => format!("[{addr}]"),
    }
}

fn resolve_local_mcp_endpoint(
    bound_ip: Option<IpAddr>,
    configured_host: &str,
    bound_port: u16,
) -> String {
    let host = match bound_ip.or_else(|| configured_host.parse::<IpAddr>().ok()) {
        Some(ip) => format_local_mcp_host(ip),
        None => "127.0.0.1".to_string(),
    };
    format!("http://{host}:{bound_port}/mcp")
}

pub struct ServerState {
    pub config: Config,
    pub auth: AuthConfig,
    pub started_at: Instant,
    pub host_state: HostRuntimeState,
    pub upstream: Option<UpstreamTarget>,
    pub shadow_logger: Option<ShadowLogger>,
    pub resume_handler: Option<ResumeHandler>,
    pub lock: std::sync::Mutex<Option<DeskServerLock>>,
    pub db: Option<Arc<DeskDb>>,
    pub data_dir: Option<PathBuf>,
    pub web_dir: Option<PathBuf>,
    pub batch2_state: Arc<Batch2State>,
    pub batch3_state: Arc<Batch3State>,
    pub batch4_state: Arc<Batch4State>,
    pub computer_use: Arc<ComputerUseManager>,
    pub model_discovery: Arc<ModelDiscoveryCache>,
    pub tailscale_serve: Arc<TailscaleServeManager>,
    pub publish_credential: Option<Arc<PublishCredentialHandle>>,
    pub vault: Arc<crate::vault::ServerVault>,
    pub ssh_attach: Arc<SshAttachManager>,
    pub encrypted_remote_hub:
        Arc<std::sync::Mutex<crate::encrypted_remote_ingress::EncryptedRemoteSessionHub>>,
    pub remote_relay_egress: Arc<crate::remote_relay_egress::RemoteRelayEgressManager>,
    #[cfg(feature = "skills-sync")]
    pub skills_sync: Option<Arc<af_skills_sync::SkillsSync>>,
    pub af_attach: Option<Arc<AfAttachSupervisor>>,
    pub af_projector: Option<Arc<AfProjector>>,
    pr_notices: watch::Sender<Vec<InboxItemRecord>>,
    pub(crate) af_cli_probe: Arc<AfCliCapabilityProbe>,
    pub factory_supervisor: Option<Arc<FactorySupervisor>>,
    pub power_gate: Arc<crate::power_gate::PowerGate>,
    pub provider_update: Arc<crate::provider_update::ProviderUpdateManager>,
    pub lsp_manager: Arc<LspManager>,
    qa_browser: Option<Arc<QaBrowserManager>>,
    live_browser: Option<Arc<LiveBrowserManager>>,
    pub direct_api: Arc<crate::direct_api::DirectApiRuntimeState>,
    pub host_resources: Arc<crate::host_resources::HostResourcesMonitor>,
    pub executed_startup_steps: Vec<StartupStep>,
    pub shutdown_tx: watch::Sender<bool>,
    pub resume_deadline_tx: watch::Sender<Option<tokio::time::Instant>>,
}

#[cfg(feature = "test-support")]
pub const TEST_BOT_FIXTURE_PORTS_ENV: &str = "AF_TEST_BOT_FIXTURE_PORTS";

#[cfg(feature = "test-support")]
pub fn parse_test_bot_fixture_ports(raw: &str) -> Result<Vec<u16>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{TEST_BOT_FIXTURE_PORTS_ENV} must not be empty"));
    }
    let mut ports = std::collections::BTreeSet::new();
    for entry in trimmed.split(',') {
        let item = entry.trim();
        if item.is_empty() || !item.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "invalid port entry {item:?} in {TEST_BOT_FIXTURE_PORTS_ENV}"
            ));
        }
        let port = item
            .parse::<u16>()
            .map_err(|_| format!("invalid port {item:?} in {TEST_BOT_FIXTURE_PORTS_ENV}"))?;
        if port == 0 {
            return Err(format!(
                "port 0 is not allowed in {TEST_BOT_FIXTURE_PORTS_ENV}"
            ));
        }
        ports.insert(port);
    }
    Ok(ports.into_iter().collect())
}

impl ServerState {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_test_qa_browser_bin(&self, bin: PathBuf) {
        if let Some(manager) = &self.qa_browser {
            manager.set_test_binary(bin).await;
        }
    }

    #[cfg(feature = "test-support")]
    pub fn allow_test_bot_fixture_port(&self, port: u16) {
        if let Some(manager) = &self.live_browser {
            manager.allow_fixture_port(port);
        }
    }

    pub fn ui_host(&self) -> &str {
        &self.auth.ui_host
    }

    pub fn ui_base_url(&self) -> String {
        self.auth.ui_base_url()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn ui_launch_url(&self) -> String {
        self.auth.ui_launch_url()
    }

    pub fn af_attach_read_view(&self) -> Arc<dyn AfAttachReadView> {
        Arc::new(AfAttachRead::new(
            self.af_attach.clone(),
            self.db.clone(),
            self.data_dir.clone(),
            self.pr_notices.subscribe(),
        ))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_test_live_browser_bin(&self, bin: Option<PathBuf>) {
        if let Some(manager) = &self.live_browser {
            manager.set_test_binary(bin).await;
        }
    }

    pub(crate) fn publish_qa_mobile_activity(
        &self,
        platform: Option<&str>,
        device_id: Option<&str>,
        action: &str,
    ) {
        self.batch4_state.publish_event(
            0,
            "qa.mobile.activity",
            None,
            None,
            serde_json::json!({
                "platform": platform,
                "deviceId": device_id,
                "action": action,
            }),
        );
    }

    pub async fn from_config(
        config: Config,
        bound_port: u16,
        resume_handler: Option<ResumeHandler>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let mut state = Self::from_config_inner(
            config,
            BoundListenAddr {
                ip: None,
                port: bound_port,
            },
            resume_handler,
            default_trust_anchors(),
            FromConfigOptions::default(),
        )
        .await?;
        state.init_af_attach(Some(AfAttachConfig::default()));
        state.init_factory_supervisor(None);
        Ok(state)
    }

    /// Initializes `ServerState` using the concrete bound `SocketAddr` for loopback/non-loopback local MCP routing.
    pub async fn from_config_for_addr(
        config: Config,
        local_addr: SocketAddr,
        resume_handler: Option<ResumeHandler>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let mut state = Self::from_config_inner(
            config,
            BoundListenAddr {
                ip: Some(local_addr.ip()),
                port: local_addr.port(),
            },
            resume_handler,
            default_trust_anchors(),
            FromConfigOptions::default(),
        )
        .await?;
        state.init_af_attach(Some(AfAttachConfig::default()));
        state.init_factory_supervisor(None);
        state.spawn_periodic_reconcile();
        Ok(state)
    }

    fn spawn_periodic_reconcile(&self) {
        let Some(dir) = self.data_dir.as_ref() else {
            return;
        };
        if self.config.headless_host || self.config.legacy_upstream.is_some() {
            return;
        }
        PeriodicReconcile::new(dir.clone(), self.publish_credential.clone())
            .spawn(self.shutdown_tx.subscribe());
    }

    /// Initializes `ServerState` with explicit publish credential options (for isolated tests or custom data volume roots).
    #[cfg(any(test, feature = "test-support"))]
    pub async fn from_config_with_publish_credential(
        config: Config,
        bound_port: u16,
        resume_handler: Option<ResumeHandler>,
        publish_credential: Option<PublishCredentialOptions>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let mut state = Self::from_config_inner(
            config,
            BoundListenAddr {
                ip: None,
                port: bound_port,
            },
            resume_handler,
            default_trust_anchors(),
            FromConfigOptions {
                publish_credential_override: publish_credential,
                ..FromConfigOptions::default()
            },
        )
        .await?;
        state.init_af_attach(Some(AfAttachConfig::default()));
        state.init_factory_supervisor(None);
        Ok(state)
    }

    fn init_factory_supervisor(&mut self, custom: Option<(FactoryPorts, FactoryLoopConfig, bool)>) {
        let startup_plan = StartupPlan::for_mode(self.config.host_mode);
        let (Some(db), Some(dir)) = (self.db.as_ref(), self.data_dir.as_ref()) else {
            return;
        };
        if self.config.legacy_upstream.is_some()
            || !startup_plan.allows(StartupStep::SpawnFactoryLoop)
        {
            return;
        }
        self.executed_startup_steps
            .push(StartupStep::SpawnFactoryLoop);
        let (mut ports, loop_cfg, use_db_inbox) = match custom {
            Some(triple) => triple,
            None => {
                let mut af_port = AfInvokerPort::new(dir.clone());
                if let Some(ref cred) = self.publish_credential {
                    af_port = af_port.with_publish_credential(Arc::clone(cred));
                }
                (
                    FactoryPorts {
                        github: Arc::new(GhCli::new()),
                        af: Arc::new(af_port),
                        clock: Arc::new(SystemClock),
                        inbox: Arc::new(DbInboxPort::new(Arc::clone(db))),
                    },
                    FactoryLoopConfig::from_env(),
                    false,
                )
            }
        };
        if use_db_inbox {
            ports.inbox = Arc::new(DbInboxPort::new(Arc::clone(db)));
        }
        let supervisor = FactorySupervisor::new(
            Arc::clone(db),
            dir.clone(),
            self.host_state.mode_handle(),
            Arc::clone(&self.batch4_state),
            ports,
            loop_cfg,
            self.shutdown_tx.subscribe(),
        );
        supervisor.set_attach_supervisor(self.af_attach.clone());
        supervisor.set_session_state(Some(Arc::clone(&self.batch3_state.session)));
        supervisor.set_utility_executor(Some(crate::utility_model::make_utility_executor(
            Arc::clone(db),
            Arc::clone(&self.batch3_state.session),
            dir.clone(),
        )));
        supervisor.spawn();
        self.batch3_state
            .set_factory_supervisor(Some(Arc::clone(&supervisor)));
        self.factory_supervisor = Some(supervisor);
    }

    fn init_af_attach(&mut self, af_attach_config: Option<AfAttachConfig>) {
        let startup_plan = StartupPlan::for_mode(self.config.host_mode);
        let Some(dir) = self.data_dir.as_ref() else {
            return;
        };
        let Some(attach_cfg) = af_attach_config else {
            return;
        };
        if self.config.legacy_upstream.is_some()
            || !startup_plan.allows(StartupStep::SpawnAfAttachLoop)
        {
            return;
        }
        self.executed_startup_steps
            .push(StartupStep::SpawnAfAttachLoop);
        let supervisor = AfAttachSupervisor::new_with_db(
            dir.clone(),
            self.host_state.mode_handle(),
            self.publish_credential.clone(),
            self.shutdown_tx.subscribe(),
            attach_cfg,
            self.db.clone(),
            Some(self.batch3_state.orchestration().clone()),
        );
        supervisor.spawn_loop();
        if let Some(db) = self.db.clone() {
            spawn_af_inbox_broadcaster(
                &supervisor,
                dir.clone(),
                db,
                Arc::clone(&self.batch4_state),
                self.pr_notices.subscribe(),
                self.shutdown_tx.subscribe(),
            );
        }
        self.batch3_state.set_af_attach(Some(
            Arc::clone(&supervisor) as Arc<dyn crate::session_extensions::AfAttachNotifier>
        ));
        self.af_attach = Some(supervisor);
    }

    async fn from_config_inner(
        config: Config,
        bound_addr: BoundListenAddr,
        resume_handler: Option<ResumeHandler>,
        trust_anchors: TrustAnchorsArg,
        options: FromConfigOptions,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let FromConfigOptions {
            isolated_discovery,
            publish_credential_override,
            #[cfg(any(test, feature = "test-support"))]
            test_tailscale_bin,
            test_hooks,
        } = options;
        let _ = &test_hooks;
        ensure_mcp_https_compat_forwarder();
        let bound_port = bound_addr.port;
        if config.legacy_upstream.is_some()
            && (config.resume_cmd.is_some() || resume_handler.is_some())
        {
            return Err(Box::new(
                crate::config::ConfigError::ResumeCmdWithLegacyUpstream,
            ));
        }
        let mut cred_opts = publish_credential_override.unwrap_or_default();
        cred_opts.forbidden_roots.push(config.lock_home.clone());
        if let Some(dir) = config.data_dir.as_ref() {
            cred_opts.forbidden_roots.push(dir.clone());
            cred_opts.forbidden_roots.push(dir.join("worktrees"));
        }
        let publish_credential = load_publish_credential(&cred_opts)?;
        let lock = Some(if config.legacy_upstream.is_some() {
            DeskServerLock::acquire_dedicated(&config.lock_home)?
        } else {
            DeskServerLock::acquire(&config.lock_home)?
        });
        let direct_api = Arc::new(crate::direct_api::DirectApiRuntimeState::default());
        let (db, data_dir) = match config.data_dir.as_ref() {
            Some(dir) => {
                let db_path = dir.join("agentflow.db");
                if db_path.is_file() {
                    af_desk_db::migrate::refuse_unknown_migrations(
                        &db_path,
                        config.migrations_dir.as_deref(),
                    )?;
                }
                if matches!(config.host_mode, HostMode::Normal | HostMode::BootHold)
                    && config.legacy_upstream.is_none()
                    && let Err(err) =
                        af_desk_db::ProjectionWriter::for_data_dir(dir).recover_interrupted_write()
                {
                    eprintln!("Projection database recovery warning: {err}");
                }
                if config.host_mode == HostMode::Normal
                    && config.legacy_upstream.is_none()
                    && db_path.is_file()
                {
                    let db_size = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
                    let startup_disk_guard = crate::disk_guard::DiskGuard::new();
                    if startup_disk_guard
                        .ensure_free_space(dir, db_size.saturating_mul(2))
                        .is_ok()
                        && let Err(err) = af_desk_db::storage_maintenance::migrate_db_to_incremental_auto_vacuum_staged(
                            &db_path,
                        )
                    {
                        if matches!(
                            err,
                            af_desk_db::DbError::Conflict {
                                code: "wal_checkpoint_incomplete",
                                ..
                            }
                        ) {
                            eprintln!(
                                "Skipping startup staged auto_vacuum migration until next boot: {err}"
                            );
                        } else {
                            return Err(Box::new(err));
                        }
                    }
                }
                let migrations_dir = config.migrations_dir.clone();
                let mut opened = if config.legacy_upstream.is_none() {
                    DeskDb::open(&db_path, migrations_dir.as_deref())?
                } else {
                    DeskDb::open_without_install_origin_init(&db_path, migrations_dir.as_deref())?
                };
                if config.legacy_upstream.is_none()
                    && let Err(err) = opened.reconcile_after_legacy_rollback(dir)
                {
                    eprintln!("Limit resume rollback reconciliation warning: {err}");
                }
                opened.set_protected_login_dirs(
                    crate::policy_shadow::collect_protected_login_dirs_with_home,
                );
                if config.legacy_upstream.is_none() {
                    opened.start_personal_drafts();
                    if crate::capability::pm_work_tasks_enabled_for_data_dir(Some(dir)) {
                        opened.recover_pm_work_tasks_on_restart()?;
                    } else {
                        opened.recover_pm_swarm_slices_on_restart()?;
                    }
                    if config.host_mode == HostMode::Normal {
                        crate::chat_attachments::recover_bot_uploads_on_boot(&opened, dir)?;
                    }
                    let restart_enabled = crate::restart_resume::enabled();
                    let settings_continue_enabled = restart_enabled
                        && af_desk_db::settings::read_continue_after_restart(
                            &af_desk_db::read_settings_json(dir),
                        );
                    if !restart_enabled {
                        if let Err(err) = opened.forget_restart_continues() {
                            eprintln!("waiting continues were not cleared: {err}");
                        }
                        if let Err(err) = opened.close_all_bot_restart_continues(
                            af_desk_db::bot_restart_continue::BotRestartContinueReason::SettingOff,
                        ) {
                            eprintln!("waiting bot continues were not cleared: {err}");
                        }
                    }
                    let _ = opened
                        .reconcile_orphaned_bot_routine_runs_on_boot_with_restart_policy(
                            settings_continue_enabled,
                        )?;
                    let _ = opened.reconcile_orphaned_bot_messages_on_boot_with_restart_policy(
                        settings_continue_enabled,
                    )?;
                    let _ = opened.reconcile_orphaned_rooms_on_boot()?;
                    let _ = opened.interrupt_open_workflow_trials_on_boot()?;
                    let _ =
                        crate::room_runner::reconcile_all_unknown_room_queue_launches(&opened, dir);
                    let _ = af_desk_db::AutomationGuardAdmissionStore::reconcile_orphaned_automation_runs_on_boot(&opened)?;
                    let _ = af_desk_db::DirectApiCallLedger::reconcile_direct_api_calls_on_boot(
                        &opened,
                    )?;
                    direct_api.mark_boot_reconciled(true);
                    direct_api.refresh_schema_ready(&opened);
                    direct_api.refresh_vault_accessible(Some(dir.as_path()), None);
                    let _ = opened.expire_pending_session_tool_approvals(
                        false,
                        "server_restarted",
                        &chrono::Utc::now().to_rfc3339(),
                    )?;
                    let _ = opened
                        .expire_orphaned_live_session_questions_on_boot("server_restarted")?;
                    let _ = opened.cancel_all_pending_secret_requests_on_boot(
                        "server_restarted",
                        &chrono::Utc::now().to_rfc3339(),
                    )?;
                    let _ = opened.revoke_all_session_work_items_tokens()?;
                    crate::policy_shadow::log_provider_policy_seed(
                        "boot",
                        opened.seed_initial_provider_policy_for_server(dir, false),
                    );
                    crate::work_items::cleanup_stale_session_work_items_mcp_files(dir);
                    crate::session_todos_fallback::cleanup_stale_fallback_todo_mcp_files(dir);
                    crate::work_items::cleanup_stale_side_chat_deliver_mcp_files(dir);
                    crate::work_items::cleanup_stale_secret_request_mcp_files(dir);
                    crate::secret_requests::cleanup_stale_secret_request_files_on_boot(dir);
                    crate::lsp_manager::bridge::cleanup_stale_lsp_bridge_mcp_files(dir);
                    crate::inline_report_mcp::cleanup_stale_inline_report_mcp_files(dir);
                    crate::mcp_marketplace_runtime::cleanup_stale_external_mcp_files(dir);
                    if config.host_mode == HostMode::Normal
                        && let Err(err) =
                            crate::routes_batch3::bots_platform::backfill_default_bot_skills_on_boot(
                                &opened, dir,
                            )
                    {
                        eprintln!("Default bot skill backfill warning: {err}");
                    }
                    opened.backfill_held_queued_turns_on_startup()?;
                }
                (Some(Arc::new(opened)), Some(dir.clone()))
            }
            None => (None, None),
        };
        if let Some(ref cred) = publish_credential {
            let pre_check = match &data_dir {
                Some(dir) => collect_projection_forbidden_roots(dir),
                None => Ok(Vec::new()),
            };
            if let Err(err) = pre_check {
                if let Some(ref opened_db) = db {
                    let _ = opened_db.close();
                }
                return Err(Box::new(err));
            }
            if config.legacy_upstream.is_none()
                && let Some(ref dir) = data_dir
            {
                let refresh_res = refresh_projection_once_for_publish_startup(
                    dir,
                    None,
                    Some(cred),
                    cred_opts.env_override.as_ref(),
                )
                .await;
                let refresh_err = match refresh_res {
                    Ok(
                        crate::features::af_cli::projector::ProjectionRefreshOutcome::AfUnavailable,
                    ) => None,
                    Ok(crate::features::af_cli::projector::ProjectionRefreshOutcome::Applied(
                        report,
                    )) if report.is_complete() => None,
                    Ok(crate::features::af_cli::projector::ProjectionRefreshOutcome::Applied(
                        report,
                    )) => {
                        let mut reasons = report.project_errors;
                        reasons.extend(report.validation_errors);
                        Some(format!(
                            "Startup af projection snapshot was incomplete before publish credential validation: {}",
                            reasons.join("; ")
                        ))
                    }
                    Err(err) => Some(format!(
                        "Startup af projection refresh failed before publish credential validation: {err}"
                    )),
                };
                if let Some(msg) = refresh_err {
                    if let Some(ref opened_db) = db {
                        let _ = opened_db.close();
                    }
                    return Err(Box::new(
                        crate::publish_credential::PublishCredentialError::unreadable(msg),
                    ));
                }
            }
            let validation =
                (|| -> Result<(), crate::publish_credential::PublishCredentialError> {
                    let mut runtime_roots = Vec::new();
                    if let Some(ref opened_db) = db {
                        runtime_roots.extend(collect_db_forbidden_roots(opened_db)?);
                    }
                    if let Some(ref dir) = data_dir {
                        runtime_roots.extend(collect_projection_forbidden_roots(dir)?);
                    }
                    cred.assert_paths_allowed(&runtime_roots)
                })();
            if let Err(err) = validation {
                if let Some(ref opened_db) = db {
                    let _ = opened_db.close();
                }
                return Err(Box::new(err));
            }
        }
        let publish_credential = publish_credential.map(Arc::new);
        let web_dir = config.web_dir.clone();
        let upstream = config
            .legacy_upstream
            .as_deref()
            .map(UpstreamTarget::parse)
            .transpose()?;
        let shadow_logger = match config.shadow_log.as_deref() {
            Some(path) => Some(ShadowLogger::open(path).await?),
            None => None,
        };
        let auth = AuthConfig::new(config.token.clone(), bound_port, &config.allowed_origins);
        let stable_host_id =
            crate::static_web::resolve_environment_id(data_dir.as_deref(), &config.instance_id);
        let host_state = HostRuntimeState::new(config.host_mode).with_host_id(stable_host_id);
        let effective_resume_handler =
            resume_handler.or_else(|| config.resume_cmd.clone().map(command_resume_handler));
        let (shutdown_tx, _) = watch::channel(false);
        let (resume_deadline_tx, _) = watch::channel(None);
        let startup_plan = StartupPlan::for_mode(config.host_mode);
        let mut executed_startup_steps = Vec::new();
        let qa_browser = if upstream.is_none() && startup_plan.allows(StartupStep::StartQaBrowser) {
            executed_startup_steps.push(StartupStep::StartQaBrowser);
            let manager = QaBrowserManager::start(
                data_dir.as_deref().unwrap_or(&config.lock_home),
                shutdown_tx.subscribe(),
            )?;
            manager.protect_port(bound_port);
            Some(manager)
        } else {
            None
        };
        let live_browser = if upstream.is_none() && startup_plan.allows(StartupStep::StartQaBrowser)
        {
            let manager = LiveBrowserManager::start(
                data_dir.as_deref().unwrap_or(&config.lock_home),
                shutdown_tx.subscribe(),
            )?;
            manager.protect_port(bound_port);
            if let Some(db_ref) = db.as_ref() {
                let active_ids = db_ref
                    .reap_stale_web_sessions_on_boot(manager.server_boot_id())
                    .map_err(|err| std::io::Error::other(err.to_string()))?;
                manager.cleanup_stale_web_sessions_on_boot(&active_ids);
            }
            Some(manager)
        } else {
            None
        };
        let provider_update = Arc::new(crate::provider_update::ProviderUpdateManager::new());
        let auth_checks = Arc::new(crate::account_auth_runtime::AuthCheckCoordinator::default());
        let usage_cache = Arc::new(crate::account_auth_runtime::UsageQueryCache::default());
        let active_account_turns =
            Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let logging_out_accounts =
            Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let lsp_manager = LspManager::start(
            data_dir
                .as_deref()
                .unwrap_or(&config.lock_home)
                .to_path_buf(),
            config.instance_id.clone(),
            shutdown_tx.subscribe(),
            db.clone(),
        );
        if config.legacy_upstream.is_none()
            && let Some(dir) = &data_dir
        {
            provider_update.recover_stale_active_updates(dir);
        }
        let mut batch2_inner = Batch2State::default();
        if config.host_mode == HostMode::Normal && config.legacy_upstream.is_none() && db.is_some()
        {
            batch2_inner.setup_recovery_scope = data_dir
                .as_deref()
                .and_then(crate::routes_batch2::setup_recovery::initialize);
        }
        batch2_inner.provider_update = Arc::clone(&provider_update);
        batch2_inner.auth_checks = Arc::clone(&auth_checks);
        batch2_inner.usage_cache = Arc::clone(&usage_cache);
        batch2_inner.active_account_turns = Arc::clone(&active_account_turns);
        batch2_inner.logging_out_accounts = Arc::clone(&logging_out_accounts);
        batch2_inner.direct_api = Arc::clone(&direct_api);
        batch2_inner.direct_api_lock = direct_api.account_lock();
        #[cfg(any(test, feature = "test-support"))]
        if let Some(raw_manifest) = test_hooks.personal_release_manifest.as_deref() {
            batch2_inner
                .personal
                .set_release_manifest_for_test(raw_manifest);
        }
        let batch2_state = Arc::new(batch2_inner);
        let batch4_state = Arc::new(Batch4State::default());
        if config.legacy_upstream.is_none()
            && let Some(opened_db) = &db
        {
            crate::event_hub::seed_db_event_cursor(opened_db, &batch4_state)
                .await
                .map_err(|err| {
                    std::io::Error::other(format!("Failed to seed DB event cursor: {err}"))
                })?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if let Some(interval) = test_hooks.delegation_poll_interval {
            batch4_state.set_delegation_poll_interval(Some(interval));
        }
        let _ = batch2_state
            .personal
            .realtime
            .set(Arc::downgrade(&batch4_state));
        if config.legacy_upstream.is_none()
            && let (Some(opened_db), Some(dir)) = (&db, &data_dir)
        {
            batch2_state.personal.initialize_on_boot(opened_db, dir);
        }
        let local_mcp_active = config.legacy_upstream.is_none() && db.is_some() && bound_port > 0;
        let personal_workflow_server = match &db {
            Some(db) if config.legacy_upstream.is_none() => {
                Some(db.start_personal_workflow_server()?)
            }
            _ => None,
        };
        let env = Arc::new(crate::runtime_state::ExecEnvState {
            provider_update: Arc::clone(&provider_update),
            ..Default::default()
        });
        let mut bot = crate::runtime_state::BotRuntimeState::new(env);
        let room_devices = Arc::downgrade(&batch2_state);
        bot.room_devices = room_devices;
        bot.direct_api = Arc::clone(&direct_api);
        let mut session = crate::session_state::SessionRuntimeState::new(Arc::new(bot));
        let report_mcp_host = local_mcp_active.then(|| {
            Arc::new(crate::report_mcp::ReportMcpHost {
                realtime: Arc::clone(&batch4_state),
                data_dir: data_dir.clone(),
                install_token: auth.token.clone(),
                version: config.version.clone(),
                batch3: Default::default(),
            })
        });
        session.report_mcp_host = report_mcp_host
            .clone()
            .map(|host| host as Arc<dyn crate::session_state::ReportServerStarter>);
        session.server_token = Some(auth.token.clone());
        session.env.register_runtime_secret(&auth.token);
        session.active_account_turns = Arc::clone(&active_account_turns);
        session.logging_out_accounts = Arc::clone(&logging_out_accounts);
        let work_board_epoch = match &db {
            Some(db) if config.legacy_upstream.is_none() => db.advance_work_board_epoch()?,
            _ => 0,
        };
        let remote_relay_status =
            crate::encrypted_remote_ingress::RemoteRelayStatusHandle::disabled();
        let batch3_state = Arc::new(Batch3State {
            personal_workflow_server,
            work_board_epoch,
            auth_checks: Arc::clone(&auth_checks),
            usage_cache: Arc::clone(&usage_cache),
            external_paired_bots: Arc::new(
                crate::external_paired_bot::ExternalPairedBotRuntime::from_env(),
            ),
            remote_relay_status: remote_relay_status.clone(),
            ..Batch3State::assemble(Arc::new(session))
        });
        if let Some(host) = &report_mcp_host {
            let _ = host.batch3.set(Arc::downgrade(&batch3_state));
        }
        batch3_state.set_host_mode(Some(host_state.mode_handle()));
        batch3_state.set_configured_bind_host(config.host.clone());
        let power_gate = Arc::new(crate::power_gate::PowerGate::new());
        if let Some(dir) = &data_dir {
            power_gate.sync_keep_awake_from_settings(dir);
        }
        batch2_state.set_power_gate(Some(Arc::clone(&power_gate)));
        batch3_state.set_power_gate(Some(Arc::clone(&power_gate)));
        batch2_state.set_limit_resume_policy_lock(Some(Arc::clone(
            &batch3_state.env.limit_resume_policy_lock,
        )));
        batch3_state.set_live_browser(live_browser.clone());
        let live_surfaces_revoke = Arc::clone(&batch3_state.live_surfaces);
        batch2_state.set_mobile_revoke_hook(Arc::new(move |change| match change {
            crate::batch2_state::MobileSessionChange::Revoked(device_id) => {
                live_surfaces_revoke.revoke_mobile_session(device_id);
            }
            crate::batch2_state::MobileSessionChange::ScopeChanged(device_id) => {
                live_surfaces_revoke.revoke_tickets_for_mobile_session(Some(device_id));
            }
        }));
        batch3_state.set_lsp_manager(Some(Arc::clone(&lsp_manager)));
        if config.legacy_upstream.is_none() {
            power_gate.refresh().await;
            power_gate.spawn_poller(shutdown_tx.subscribe());
            if let (Some(opened_db), Some(dir)) = (&db, &data_dir) {
                provider_update.spawn_auto_update_scheduler(
                    Arc::clone(opened_db),
                    dir.clone(),
                    host_state.mode_handle(),
                    Arc::clone(&batch2_state.setup_status_cache),
                    publish_credential.clone(),
                    shutdown_tx.subscribe(),
                );
            }
        }
        batch3_state.set_shutdown_rx(Some(shutdown_tx.subscribe()));
        batch3_state.set_sandbox_host(
            crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
                data_dir: data_dir.clone(),
                lock_home: Some(config.lock_home.clone()),
                token_file:
                    crate::providers::agy_sandbox_profile::parse_token_file_from_process_args(),
                desk_port: (bound_port > 0).then_some(bound_port),
                attach_port: None,
            },
        );
        if local_mcp_active {
            batch3_state.set_local_mcp_endpoint(Some(resolve_local_mcp_endpoint(
                bound_addr.ip,
                &config.host,
                bound_port,
            )));
        }
        batch4_state.set_host_mode(Some(host_state.mode_handle()));
        batch4_state.set_setup_status_cache(Some(batch2_state.setup_status_cache.clone()));
        let computer_use = Arc::clone(&batch4_state.computer_use);
        let model_discovery = Arc::new(match isolated_discovery {
            Some((home, bin_dir, disable_live)) => {
                if let Ok(mut guard) = batch3_state.env.isolated_home.lock() {
                    *guard = Some(home.clone());
                }
                #[cfg(any(test, feature = "test-support"))]
                if !disable_live && let Some(dir) = data_dir.as_deref() {
                    ModelDiscoveryCache::new_with_isolated_live_enabled(dir, home, &bin_dir)
                } else {
                    ModelDiscoveryCache::new_with_isolation(
                        data_dir.as_deref(),
                        Some(home),
                        Some(bin_dir.display().to_string()),
                        true,
                    )
                }
                #[cfg(not(any(test, feature = "test-support")))]
                {
                    let _ = disable_live;
                    ModelDiscoveryCache::new_with_isolation(
                        data_dir.as_deref(),
                        Some(home),
                        Some(bin_dir.display().to_string()),
                        true,
                    )
                }
            }
            None => ModelDiscoveryCache::new(data_dir.as_deref()),
        });
        batch3_state.set_model_discovery(Some(Arc::clone(&model_discovery)));
        let tailscale_serve = Arc::new(TailscaleServeManager::with_data_dir(
            if config.legacy_upstream.is_none() {
                data_dir.clone()
            } else {
                None
            },
        ));
        #[cfg(any(test, feature = "test-support"))]
        if let Some(bin) = test_tailscale_bin {
            tailscale_serve.set_test_binary(Some(bin));
        }
        let ssh_attach_enabled = config.ssh_attach_enabled();
        if ssh_attach_enabled {
            if let Some(manager) = &qa_browser {
                manager.protect_port(config.effective_attach_port());
            }
            if let Some(manager) = &live_browser {
                manager.protect_port(config.effective_attach_port());
            }
        }
        let ssh_attach = Arc::new(SshAttachManager::new(
            ssh_attach_enabled,
            config.instance_id.clone(),
            config.version.clone(),
        ));
        let _ = batch2_state
            .personal
            .attach
            .set(Arc::downgrade(&ssh_attach));
        let _ = batch3_state
            .bot
            .room_attach
            .set(Arc::downgrade(&ssh_attach));
        if config.legacy_upstream.is_none()
            && let Some(notify_db) = &db
        {
            crate::orchestration::fleet_runtime::sync_global_hold_with_estop(
                notify_db,
                &batch3_state.orchestration().fleet,
            )
            .await;
            if let Some(dir) = &data_dir {
                model_discovery.set_on_models_discovered(Some(build_models_discovered_enroller(
                    Arc::clone(notify_db),
                    Arc::clone(&batch4_state),
                    dir.clone(),
                )));
                re_enroll_cached_live_models(notify_db, &batch4_state, dir, &model_discovery).await;
            }
            model_discovery.set_on_updated(Some(build_providers_updated_notifier(
                Arc::clone(notify_db),
                Arc::clone(&batch4_state),
            )));
            if config.host_mode == HostMode::Normal {
                crate::session_cli_process::reconcile_orphaned_session_cli_processes_on_boot(
                    notify_db,
                )
                .await;
                let usage_db = Arc::clone(notify_db);
                tokio::spawn(async move {
                    crate::cut_turn_usage::recover_cut_turns(&usage_db, None).await;
                });
                crate::routes_batch3::mobile_parity::spawn_push_dispatcher(
                    Arc::clone(notify_db),
                    Arc::clone(&batch2_state),
                    Arc::clone(&batch4_state),
                    Arc::clone(&batch3_state.mobile_parity),
                    shutdown_tx.subscribe(),
                );
            } else {
                crate::session_cli_process::spawn_boot_reconcile_when_normal(
                    Arc::clone(notify_db),
                    Arc::clone(&batch3_state.session),
                )
                .await;
            }
            if config.host_mode == HostMode::Normal
                && let Some(dir) = &data_dir
            {
                let _ = crate::features::af_cli::delegation::resume_active_af_delegations_on_boot(
                    Arc::clone(notify_db),
                    Arc::clone(&batch4_state),
                    dir.clone(),
                    Some(shutdown_tx.subscribe()),
                );
            }
            if let Some(dir) = &data_dir {
                let env = crate::completion_checks::CheckEnv {
                    db: Arc::clone(notify_db),
                    state: Arc::clone(&batch3_state.session),
                    realtime: Arc::clone(&batch4_state),
                    data_dir: dir.clone(),
                };
                if config.host_mode == HostMode::Normal {
                    crate::completion_checks::reconcile_on_boot(&env).await;
                } else {
                    crate::completion_checks::spawn_boot_reconcile_when_normal(env);
                }
            }
        }
        if config.legacy_upstream.is_none()
            && let Some(dir) = &data_dir
        {
            if startup_plan.allows(StartupStep::WriteServerJson) {
                executed_startup_steps.push(StartupStep::WriteServerJson);
                write_server_json_atomic(dir, bound_port, &config.version)?;
            }
            if startup_plan.allows(StartupStep::LoadMobileSessions) {
                executed_startup_steps.push(StartupStep::LoadMobileSessions);
                batch2_state.load_mobile_sessions(dir);
                if let Some(ref open_db) = db {
                    let revoked = open_db.list_revoked_mobile_device_ids()?;
                    batch2_state.drop_revoked_mobile_sessions(&revoked);
                    if !revoked.is_empty() {
                        let net = crate::network_config_file::read_network_json(dir, bound_port);
                        let stale_revoked: Vec<String> = net
                            .get("devices")
                            .and_then(serde_json::Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|d| d.get("id").and_then(serde_json::Value::as_str))
                                    .filter(|id| revoked.contains(*id))
                                    .map(ToString::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !stale_revoked.is_empty() {
                            batch2_state.record_revoked_cleanup_ids(stale_revoked);
                        }
                    }
                    if let Err(err) =
                        crate::routes_batch2::network_mobile_config::flush_expired_mobile_devices_detailed(
                            open_db,
                            &batch2_state,
                            dir,
                            bound_port,
                            Some(&batch4_state),
                            false,
                        )
                        .await
                    {
                        match err {
                            crate::routes_batch2::network_mobile_config::FlushExpiredError::Persist(
                                msg,
                            ) => {
                                eprintln!(
                                    "Expired mobile device cleanup deferred on startup: {msg}"
                                );
                            }
                            crate::routes_batch2::network_mobile_config::FlushExpiredError::Hold(
                                msg,
                            ) => {
                                return Err(Box::new(std::io::Error::other(msg)));
                            }
                        }
                    }
                }
            }
            if startup_plan.allows(StartupStep::ReconcileTailscaleServe) {
                executed_startup_steps.push(StartupStep::ReconcileTailscaleServe);
                let migrate_missing_desired =
                    matches!(config.host_mode, HostMode::Normal | HostMode::BootHold);
                tailscale_serve
                    .reconcile_stale_route_with_migration(migrate_missing_desired)
                    .await;
            } else if matches!(config.host_mode, HostMode::Quarantine | HostMode::Adopting) {
                tailscale_serve.reconcile_stale_route().await;
            }
            if startup_plan.allows(StartupStep::SpawnModelDiscovery)
                && !model_discovery.is_live_discovery_disabled()
            {
                executed_startup_steps.push(StartupStep::SpawnModelDiscovery);
                let cache = Arc::clone(&model_discovery);
                let warmup_dir = dir.clone();
                let warmup_db = db.clone();
                let mut discovery_shutdown = shutdown_tx.subscribe();
                tokio::spawn(async move {
                    let fetch_accounts = || async {
                        match &warmup_db {
                            Some(db_arc) => {
                                crate::routes_batch1::run_db(db_arc, |d| d.list_provider_accounts())
                                    .await
                                    .unwrap_or_default()
                            }
                            None => Vec::new(),
                        }
                    };
                    let accounts = fetch_accounts().await;
                    cache.warmup(&warmup_dir, &accounts).await;
                    if let Some(db_arc) = &warmup_db
                        && let Ok((limits, usage_accounts)) =
                            crate::routes_batch1::run_db(db_arc, |d| d.usage_limits_with_accounts())
                                .await
                    {
                        let verified_host: Vec<crate::providers::SupportedProvider> =
                            crate::providers::SupportedProvider::ALL
                                .into_iter()
                                .filter(|&p| cache.has_verified_host_quota_provider(p))
                                .collect();
                        cache.trigger_host_quota_probe_if_needed(
                            db_arc,
                            &warmup_dir,
                            &limits,
                            &usage_accounts,
                            &verified_host,
                        );
                    }

                    let mut ticker = tokio::time::interval(Duration::from_secs(30 * 60));
                    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    ticker.tick().await;
                    loop {
                        tokio::select! {
                            _ = ticker.tick() => {
                                if *discovery_shutdown.borrow() {
                                    break;
                                }
                                let accounts = fetch_accounts().await;
                                cache.refresh_stale_providers(&warmup_dir, &accounts).await;
                            }
                            changed = discovery_shutdown.changed() => {
                                if changed.is_err() || *discovery_shutdown.borrow() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
            if startup_plan.allows(StartupStep::SpawnRoutineScheduler)
                && std::env::var("AFDESK_DISABLE_ROUTINE_SCHEDULER").as_deref() != Ok("1")
                && let Some(sched_db) = &db
            {
                executed_startup_steps.push(StartupStep::SpawnRoutineScheduler);
                if config.host_mode == HostMode::Normal && config.legacy_upstream.is_none() {
                    crate::skill_evaluation::spawn(
                        Arc::clone(sched_db),
                        dir.clone(),
                        Arc::clone(&model_discovery),
                        Arc::clone(&power_gate),
                        host_state.mode_handle(),
                        shutdown_tx.subscribe(),
                    );
                }
                crate::schedule::spawn_routine_scheduler(
                    Arc::clone(sched_db),
                    Arc::clone(&batch3_state.bot),
                    Arc::clone(&batch4_state),
                    dir.clone(),
                    Arc::clone(&power_gate),
                    shutdown_tx.subscribe(),
                );
                if std::env::var("AFDESK_DISABLE_AUTOMATION_SCHEDULER").as_deref() != Ok("1") {
                    crate::automation_engine::spawn_automation_scheduler(
                        Arc::clone(sched_db),
                        Arc::clone(&batch3_state.session),
                        Arc::clone(&batch4_state),
                        dir.clone(),
                        Arc::clone(&power_gate),
                        shutdown_tx.subscribe(),
                    );
                }
                crate::session_schedules::spawn_session_schedule_loop(
                    crate::session_schedules::ScheduleRuntime {
                        db: Arc::clone(sched_db),
                        state: Arc::clone(&batch3_state.session),
                        realtime: Arc::clone(&batch4_state),
                        data_dir: dir.clone(),
                    },
                    Arc::clone(&power_gate),
                    shutdown_tx.subscribe(),
                );
                if std::env::var("AFDESK_DISABLE_WORKFLOW_RUNTIME").as_deref() != Ok("1") {
                    crate::workflow_runtime::spawn_workflow_runtime(
                        Arc::clone(sched_db),
                        Arc::clone(&batch3_state),
                        Arc::clone(&batch4_state),
                        dir.clone(),
                        shutdown_tx.subscribe(),
                    );
                }
                if std::env::var("AFDESK_DISABLE_WEBHOOK_WAKE_WORKER").as_deref() != Ok("1") {
                    crate::workflow_runtime::spawn_webhook_wake_worker(
                        Arc::clone(sched_db),
                        Arc::clone(&batch3_state),
                        Arc::clone(&batch4_state),
                        dir.clone(),
                        shutdown_tx.subscribe(),
                    );
                }
                if config.host_mode == HostMode::Normal
                    && config.legacy_upstream.is_none()
                    && std::env::var("AFDESK_DISABLE_PR_FEEDBACK_POLL").as_deref() != Ok("1")
                {
                    crate::session_pr_feedback::spawn_session_pr_feedback_poller(
                        crate::automation_engine::AutomationRuntime {
                            db: Arc::clone(sched_db),
                            state: Arc::clone(&batch3_state.session),
                            realtime: Arc::clone(&batch4_state),
                            data_dir: dir.clone(),
                        },
                        shutdown_tx.subscribe(),
                    );
                }
            }
            if config.legacy_upstream.is_none()
                && let Some(work_db) = &db
            {
                crate::orchestration::pm_work::spawn_work_supervisor(
                    crate::orchestration::pm_work::WorkSupervisor {
                        db: Arc::clone(work_db),
                        state: Arc::clone(&batch3_state.session),
                        work_tasks: Arc::clone(batch3_state.work_tasks()),
                        realtime: Arc::clone(&batch4_state),
                        data_dir: dir.clone(),
                        shutdown: shutdown_tx.subscribe(),
                        actions: Arc::new(crate::routes_batch3::RouteWorkTaskActions(Arc::clone(
                            &batch3_state,
                        ))),
                    },
                );
            }
            if config.host_mode == HostMode::Normal
                && let Some(fleet_db) = &db
            {
                crate::orchestration::fleet_runtime::spawn_fleet_poll_loop(
                    Arc::clone(fleet_db),
                    dir.clone(),
                    batch3_state.orchestration(),
                    crate::routes_batch3::sessions_inbox_orch::EnvRoleWakePort {
                        db: Arc::clone(fleet_db),
                        state: Arc::clone(&batch3_state.session),
                        realtime: Arc::clone(&batch4_state),
                        data_dir: dir.clone(),
                    },
                    shutdown_tx.subscribe(),
                );
            }
            if startup_plan.allows(StartupStep::SpawnLimitResumeLoop)
                && let Some(resume_db) = &db
            {
                executed_startup_steps.push(StartupStep::SpawnLimitResumeLoop);
                crate::limit_resume::spawn_limit_resume_loop(
                    crate::limit_resume::LimitResumeRuntime {
                        db: Arc::clone(resume_db),
                        state: Arc::clone(&batch3_state.session),
                        realtime: Arc::clone(&batch4_state),
                        data_dir: dir.clone(),
                    },
                    af_desk_routes::restart_continue::line(),
                    shutdown_tx.subscribe(),
                );
            }
        }
        #[cfg(feature = "skills-sync")]
        let skills_sync = match (&data_dir, config.legacy_upstream.is_none()) {
            (Some(dir), true) if startup_plan.allows(StartupStep::BuildSkillsSync) => {
                executed_startup_steps.push(StartupStep::BuildSkillsSync);
                let sync = crate::skills_sync::build(
                    dir,
                    trust_anchors,
                    tokio::runtime::Handle::current(),
                );
                if startup_plan.allows(StartupStep::SpawnSkillsSyncLoop) {
                    executed_startup_steps.push(StartupStep::SpawnSkillsSyncLoop);
                    crate::skills_sync::spawn_loop(Arc::clone(&sync), shutdown_tx.subscribe());
                }
                Some(sync)
            }
            _ => None,
        };
        #[cfg(not(feature = "skills-sync"))]
        let _ = trust_anchors;
        let vault = Arc::new(crate::vault::ServerVault::new_for_runtime(data_dir.clone()));
        let _ = vault.load_persisted();
        let boot_now_ms = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0);
        let _ = vault.load_secret_requests(boot_now_ms);
        if let Some(ref opened_db) = db {
            let _ = crate::secret_requests::sweep_expired_secret_requests(
                opened_db,
                Some(&vault),
                boot_now_ms,
            );
        }
        batch3_state.set_vault(Some(Arc::clone(&vault)));
        if let Some(dir) = &data_dir
            && config.legacy_upstream.is_none()
            && startup_plan.allows(StartupStep::SpawnStorageMaintenance)
            && std::env::var("AFDESK_DISABLE_STORAGE_MAINTENANCE").as_deref() != Ok("1")
            && let Some(maint_db) = &db
        {
            executed_startup_steps.push(StartupStep::SpawnStorageMaintenance);
            crate::storage_maintenance_task::spawn_storage_maintenance(
                Arc::clone(maint_db),
                Arc::clone(&batch4_state),
                Arc::clone(&batch3_state.storage_gate),
                Arc::clone(&batch3_state.disk_guard),
                dir.clone(),
                Some(Arc::clone(&vault)),
                shutdown_tx.subscribe(),
            );
        }
        if config.legacy_upstream.is_none() {
            let startup_boundaries = crate::personal_host::inspect_host_boundaries(
                &config.host,
                data_dir.as_deref(),
                Some(batch3_state.disk_guard.as_ref()),
                live_browser.as_ref(),
                Some(&vault),
                &crate::personal_host::HostBoundaryOverrides::default(),
            );
            batch3_state
                .personal_host
                .record_startup_report(startup_boundaries);
        }
        let af_projector = if config.legacy_upstream.is_none()
            && config.host_mode == HostMode::Normal
            && let (Some(dir), Some(db)) = (&data_dir, &db)
        {
            #[cfg(any(test, feature = "test-support"))]
            let projector = AfProjector::new_with_realtime_and_poll_interval(
                dir.clone(),
                publish_credential.clone(),
                shutdown_tx.subscribe(),
                Some((Arc::clone(db), Arc::clone(&batch4_state))),
                test_hooks.projection_poll_interval,
            );
            #[cfg(not(any(test, feature = "test-support")))]
            let projector = AfProjector::new_with_realtime(
                dir.clone(),
                publish_credential.clone(),
                shutdown_tx.subscribe(),
                Some((Arc::clone(db), Arc::clone(&batch4_state))),
            );
            Some(projector)
        } else {
            None
        };
        let af_cli_probe = Arc::new(
            AfCliCapabilityProbe::new(data_dir.clone())
                .with_publish_isolation(publish_credential.is_some()),
        );
        if batch3_state.session.work_tasks_host.get().is_none() {
            return Err(std::io::Error::other(
                "work_tasks_host was not registered on SessionRuntimeState",
            )
            .into());
        }
        if batch3_state.session.pm_turn_starter.get().is_none() {
            return Err(std::io::Error::other(
                "pm_turn_starter was not registered on SessionRuntimeState",
            )
            .into());
        }
        let host_resources = Arc::new(crate::host_resources::HostResourcesMonitor::new(
            Arc::clone(&batch3_state.disk_guard),
        ));
        host_resources.set_data_dir(data_dir.clone());
        host_resources.set_own_port(auth.port);
        let encrypted_remote_host_id =
            if af_protocol::validate_remote_identifier(&config.instance_id, "hostId").is_ok() {
                config.instance_id.as_str()
            } else {
                "host-disabled"
            };
        let encrypted_remote_hub = Arc::new(std::sync::Mutex::new(
            crate::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(
                encrypted_remote_host_id,
                1,
            )
            .map_err(|err| std::io::Error::other(err.to_string()))?,
        ));
        batch2_state.attach_encrypted_remote_hub(Arc::clone(&encrypted_remote_hub));
        let remote_relay_egress = Arc::new(
            crate::remote_relay_egress::RemoteRelayEgressManager::from_env(
                remote_relay_status,
                encrypted_remote_host_id,
                config.host_mode,
                upstream.is_some(),
            ),
        );
        Ok(Self {
            config,
            auth,
            started_at: Instant::now(),
            host_state,
            upstream,
            shadow_logger,
            resume_handler: effective_resume_handler,
            lock: std::sync::Mutex::new(lock),
            db,
            data_dir,
            web_dir,
            batch2_state,
            batch3_state,
            batch4_state,
            computer_use,
            model_discovery,
            tailscale_serve,
            publish_credential,
            vault,
            ssh_attach,
            encrypted_remote_hub,
            remote_relay_egress,
            #[cfg(feature = "skills-sync")]
            skills_sync,
            af_attach: None,
            af_projector,
            pr_notices: watch::Sender::new(Vec::new()),
            af_cli_probe,
            factory_supervisor: None,
            power_gate,
            provider_update,
            lsp_manager,
            qa_browser,
            live_browser,
            direct_api,
            host_resources,
            executed_startup_steps,
            shutdown_tx,
            resume_deadline_tx,
        })
    }

    pub async fn start_ingresses(state: &Arc<Self>) -> Result<(), std::io::Error> {
        Self::start_ssh_attach(state).await?;
        if state.config.legacy_upstream.is_none()
            && let Some(db) = state.db.clone()
        {
            crate::event_hub::start_db_event_watcher(
                db,
                Arc::clone(&state.batch4_state),
                state.shutdown_tx.subscribe(),
            )
            .await
            .map_err(|err| {
                std::io::Error::other(format!("Failed to start DB event watcher: {err}"))
            })?;
        }
        Self::spawn_tailscale_desired_restore(state);
        state.remote_relay_egress.start(state);
        if let Some(projector) = &state.af_projector {
            projector.start();
        }
        if let (Some(projector), Some(dir)) = (&state.af_projector, &state.data_dir) {
            spawn_pr_observer(
                PrObserver::new(
                    dir.clone(),
                    GhCli::new(),
                    state.publish_credential.clone(),
                    state.pr_notices.clone(),
                ),
                Arc::clone(projector),
                state.host_state.mode_handle(),
                state.shutdown_tx.subscribe(),
            );
        }
        state.af_cli_probe.spawn_refresh();
        tokio::task::spawn_blocking(crate::capability::prewarm_host_capability_probes);
        if state.config.host_mode == HostMode::Normal
            && state.config.legacy_upstream.is_none()
            && let (Some(db), Some(data_dir)) = (state.db.clone(), state.data_dir.clone())
        {
            crate::workflow_runtime::telegram_receive::spawn_telegram_receive(
                crate::workflow_runtime::telegram_receive::TelegramReceiveRuntime {
                    model_discovery: Arc::clone(&state.model_discovery),
                    db,
                    b2: Arc::clone(&state.batch2_state),
                    state: Arc::clone(&state.batch3_state),
                    realtime: Arc::clone(&state.batch4_state),
                    data_dir,
                    host_state: crate::routes_wave0::HostRuntimeState::from_mode_handle(
                        state.host_state.mode_handle(),
                    ),
                    install_token: state.auth.token.clone(),
                    version: state.config.version.clone(),
                    port: state.auth.port,
                    shutdown_rx: state.shutdown_tx.subscribe(),
                },
            );
            state.host_resources.set_data_dir(state.data_dir.clone());
            state.host_resources.set_own_port(state.auth.port);
            crate::host_resources::spawn_host_resources_watcher(
                Arc::clone(&state.host_resources),
                state.db.clone(),
                Arc::clone(&state.batch4_state),
                state.shutdown_tx.subscribe(),
            );
        }
        Ok(())
    }

    async fn start_ssh_attach(state: &Arc<Self>) -> Result<(), std::io::Error> {
        let allow_ssh_attach = state.config.ssh_attach_enabled();
        if !allow_ssh_attach {
            return Ok(());
        }
        let attach_port = state.config.effective_attach_port();
        let listener = TcpListener::bind(("127.0.0.1", attach_port)).await?;
        let bound_port = listener.local_addr()?.port();
        state.batch3_state.set_sandbox_attach_port(bound_port);
        if let Some(manager) = &state.qa_browser {
            manager.protect_port(bound_port);
        }
        if let Some(manager) = &state.live_browser {
            manager.protect_port(bound_port);
        }
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(serve_ingress_listener(
            listener,
            Arc::clone(state),
            IngressMode::SshAttach {
                attach_port: bound_port,
            },
            MAX_CONCURRENT_CONNECTIONS,
            stop_rx,
        ));
        state
            .ssh_attach
            .set_listener_handle(bound_port, stop_tx, task);
        Ok(())
    }

    fn spawn_tailscale_desired_restore(state: &Arc<Self>) {
        let allow_tailscale_restore = matches!(
            state.host_state.current_mode(),
            HostMode::Normal | HostMode::BootHold
        ) && state.config.legacy_upstream.is_none();
        if !allow_tailscale_restore || state.data_dir.is_none() {
            return;
        }
        if !state
            .tailscale_serve
            .read_desired_state()
            .is_some_and(|desired| desired.desired)
        {
            return;
        }
        let restore_state = Arc::clone(state);
        let shutdown_rx = state.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let paired_count = restore_state.batch2_state.mobile_session_count();
            let _ = restore_state
                .tailscale_serve
                .restore_desired_serve(
                    Arc::clone(&restore_state),
                    paired_count,
                    shutdown_rx,
                    DEFAULT_RESTORE_RETRY_DELAYS,
                )
                .await;
        });
    }

    pub fn personal_reply_style_state(&self) -> capability::State {
        match &self.db {
            Some(db) => self
                .batch2_state
                .personal
                .reply_style_state(db, &self.batch2_state),
            None => capability::State::Unavailable(capability::Reason::Disabled),
        }
    }

    pub fn release_lock(&self) {
        self.batch2_state.provider_login_sessions.shutdown();
        if self.config.legacy_upstream.is_none()
            && let Some(dir) = &self.data_dir
        {
            remove_owned_server_json(dir);
        }
        if let Some(db) = &self.db {
            if self.config.legacy_upstream.is_none() {
                self.batch2_state
                    .personal
                    .finish(&self.batch2_state, db, self.data_dir.as_deref());
            }
            let _ = db.close();
        }
        if let Ok(mut guard) = self.lock.lock()
            && let Some(mut lock) = guard.take()
        {
            lock.release();
        }
    }
}

fn build_models_discovered_enroller(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
) -> ModelsDiscoveredEnroller {
    Arc::new(move |provider, model_ids| {
        let db = Arc::clone(&db);
        let realtime = Arc::clone(&realtime);
        let data_dir = data_dir.clone();
        Box::pin(async move {
            let prov_for_log = provider.clone();
            let enrolled = crate::routes_batch1::run_db(&db, move |d| {
                d.enroll_discovered_provider_models(&data_dir, &provider, &model_ids)
            })
            .await;
            match enrolled {
                Ok(true) => sync_db_events_and_notify(&db, &realtime).await,
                Ok(false) => {}
                Err(err) => {
                    eprintln!(
                        "policy_shadow: discovered model enrollment failed for provider={prov_for_log}: {err}"
                    );
                }
            }
        })
    })
}

async fn re_enroll_cached_live_models(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    model_discovery: &ModelDiscoveryCache,
) {
    match crate::routes_batch1::run_db(db, |d| d.list_provider_accounts()).await {
        Ok(accounts) => model_discovery.bind_account_db(data_dir, db, &accounts),
        Err(err) => {
            eprintln!("model cache account reconciliation failed: {err}");
            return;
        }
    }
    let entries = model_discovery.cached_live_model_ids_by_provider();
    let mut changed = false;
    for (provider, model_ids) in entries {
        let dir = data_dir.to_path_buf();
        let prov_for_log = provider.clone();
        let enrolled = crate::routes_batch1::run_db(db, move |d| {
            d.enroll_discovered_provider_models(&dir, &provider, &model_ids)
        })
        .await;
        match enrolled {
            Ok(true) => changed = true,
            Ok(false) => {}
            Err(err) => {
                eprintln!(
                    "policy_shadow: boot cached model enrollment failed for provider={prov_for_log}: {err}"
                );
            }
        }
    }
    if changed {
        sync_db_events_and_notify(db, realtime).await;
    }
}

fn build_providers_updated_notifier(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
) -> ProvidersUpdatedNotifier {
    Arc::new(move |ev| {
        let db = Arc::clone(&db);
        let realtime = Arc::clone(&realtime);
        Box::pin(async move {
            let payload = serde_json::json!({
                "provider": ev.provider,
                "status": ev.status,
                "modelCount": ev.model_count,
                "fetchedAt": ev.fetched_at,
                "reason": ev.reason,
            });
            let _ = crate::routes_batch1::run_db(&db, move |d| {
                d.append_event(None, "providers.updated", &payload)
            })
            .await;
            sync_db_events_and_notify(&db, &realtime).await;
        })
    })
}

fn write_server_json_atomic(dir: &Path, port: u16, version: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let pid = std::process::id();
    let started_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let payload = serde_json::json!({
        "pid": pid,
        "port": port,
        "version": version,
        "startedAt": started_at,
        "runtime": "af-desk-server"
    });
    let encoded = serde_json::to_vec_pretty(&payload)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    let seq = SERVER_JSON_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("server.json.tmp-{pid}-{seq}"));
    let final_path = dir.join("server.json");

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW);
    }

    let mut file = options.open(&tmp_path)?;
    let write_res = (|| -> std::io::Result<()> {
        file.write_all(&encoded)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn remove_owned_server_json(dir: &Path) {
    let server_json_path = dir.join("server.json");
    let Ok(meta) = fs::symlink_metadata(&server_json_path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return;
    }
    let Ok(raw) = fs::read_to_string(&server_json_path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    if parsed.get("pid").and_then(serde_json::Value::as_u64) == Some(u64::from(std::process::id()))
    {
        let _ = fs::remove_file(&server_json_path);
    }
}

pub struct RunningServer {
    pub local_addr: SocketAddr,
    state: Arc<ServerState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), std::io::Error>>,
}

impl RunningServer {
    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    pub fn ui_host(&self) -> &str {
        self.state.ui_host()
    }

    pub fn ui_base_url(&self) -> String {
        self.state.ui_base_url()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn ui_launch_url(&self) -> String {
        self.state.ui_launch_url()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn ssh_attach_port(&self) -> Option<u16> {
        self.state.ssh_attach.bound_port()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn tailscale_ingress_port(&self) -> Option<u16> {
        self.state.tailscale_serve.active_ingress_port()
    }

    pub fn tailscale_enabled(&self) -> bool {
        self.state.tailscale_serve.is_enabled()
    }

    pub fn instance_id(&self) -> &str {
        &self.state.config.instance_id
    }

    pub fn current_host_mode(&self) -> HostMode {
        self.state.host_state.current_mode()
    }

    pub fn executed_startup_steps(&self) -> &[StartupStep] {
        &self.state.executed_startup_steps
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_qa_browser(&self) -> bool {
        self.state.qa_browser.is_some()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn af_attach(&self) -> Option<Arc<AfAttachSupervisor>> {
        self.state.af_attach.clone()
    }

    pub fn computer_use(&self) -> &Arc<ComputerUseManager> {
        &self.state.computer_use
    }

    pub fn orchestration(&self) -> &crate::orchestration::fleet_runtime::OrchestrationRuntime {
        self.state.batch3_state.orchestration()
    }

    pub fn power_gate(&self) -> &Arc<crate::power_gate::PowerGate> {
        &self.state.power_gate
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_power_provider(
        &self,
        provider: Option<Arc<dyn crate::power_gate::PowerStateProvider>>,
    ) {
        self.state.power_gate.set_test_provider(provider);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_connector_egress_override(
        &self,
        host_port: impl Into<String>,
        addr: std::net::SocketAddr,
    ) {
        self.state
            .batch3_state
            .set_connector_egress_override(host_port, addr);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_imap_test_ca_file(&self, host_port: impl Into<String>, ca_file: std::path::PathBuf) {
        self.state
            .batch3_state
            .set_imap_test_ca_file(host_port, ca_file);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn replace_test_vault(&self, vault: Arc<crate::vault::ServerVault>) {
        self.state.batch3_state.set_vault(Some(vault));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_host_boundary_overrides(
        &self,
        overrides: crate::personal_host::HostBoundaryOverrides,
    ) {
        self.state
            .batch3_state
            .personal_host
            .set_overrides(overrides);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn batch3_state(&self) -> &Arc<crate::routes_batch3::Batch3State> {
        &self.state.batch3_state
    }

    pub fn external_paired_bots(
        &self,
    ) -> &Arc<crate::external_paired_bot::ExternalPairedBotRuntime> {
        self.state.batch3_state.external_paired_bots()
    }

    pub fn paired_bot_turn_bridge(&self) -> crate::external_paired_bot::PairedBotTurnBridge<'_> {
        self.state
            .batch3_state
            .paired_bot_turn_bridge(self.state.db.as_deref())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_secret_request_deps(
        &self,
    ) -> (
        Option<Arc<DeskDb>>,
        Arc<Batch4State>,
        Option<Arc<crate::vault::ServerVault>>,
    ) {
        (
            self.state.db.clone(),
            Arc::clone(&self.state.batch4_state),
            self.state.batch3_state.vault(),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn direct_api_state(&self) -> &Arc<crate::direct_api::DirectApiRuntimeState> {
        &self.state.direct_api
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_transport(
        &self,
        transport: Arc<dyn crate::direct_api::DirectApiTransport>,
    ) {
        self.state.direct_api.set_test_transport(transport);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_pricing(
        &self,
        pricing: Arc<dyn crate::direct_api::DirectApiPricingCatalog>,
    ) {
        self.state.direct_api.set_test_pricing(pricing);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_key_provider(
        &self,
        keys: Option<Arc<dyn crate::direct_api::DirectApiKeyProvider>>,
    ) {
        self.state.direct_api.set_test_key_provider(keys);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_runtime_enabled(
        &self,
        runtime: crate::direct_api::DirectApiRuntime,
        enabled: bool,
    ) {
        self.state
            .direct_api
            .set_test_runtime_enabled(runtime, enabled);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_vault_accessible(&self, accessible: Option<bool>) {
        self.state.direct_api.set_test_vault_accessible(accessible);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_schema_ready(&self, ready: Option<bool>) {
        self.state.direct_api.set_test_schema_ready(ready);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_boot_reconciled(&self, reconciled: bool) {
        self.state.direct_api.set_test_boot_reconciled(reconciled);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_mobile_push_config_override(
        &self,
        cfg: Option<crate::routes_batch3::mobile_parity::PushConfig>,
    ) {
        self.state
            .batch3_state
            .mobile_parity
            .set_push_config_override(cfg);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn expire_test_oauth_sessions(&self) {
        self.state.batch3_state.expire_oauth_sessions();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_voice_config(&self, cfg: Option<crate::routes_batch3::voice::VoiceTestConfig>) {
        self.state.batch3_state.voice_state.set_test_config(cfg);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_workflow_step_runner(
        &self,
        runner: Option<Arc<dyn crate::workflow_runtime::WorkflowStepRunner>>,
    ) {
        *self
            .state
            .batch3_state
            .test_workflow_step_runner
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = runner;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_webhook_wake_runner(
        &self,
        runner: Option<Arc<dyn crate::workflow_runtime::WebhookWakeRunner>>,
    ) {
        *self
            .state
            .batch3_state
            .test_webhook_wake_runner
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = runner;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_improvement_reviewer_runner(
        &self,
        runner: Option<
            Arc<dyn crate::self_improvement::project_improvement::ImprovementReviewerRunner>,
        >,
    ) {
        *self
            .state
            .batch3_state
            .test_improvement_reviewer_runner
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = runner;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_improvement_proposal_runner(
        &self,
        runner: Option<
            Arc<dyn crate::self_improvement::project_improvement::ImprovementProposalRunner>,
        >,
    ) {
        *self
            .state
            .batch3_state
            .test_improvement_proposal_runner
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = runner;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_project_improvement_handoff_state(
        &self,
        state: Option<crate::capability::State>,
    ) {
        *self
            .state
            .batch3_state
            .test_project_improvement_handoff_state
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = state;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_telegram_receive_interval(&self, interval: Option<Duration>) {
        *self
            .state
            .batch3_state
            .test_telegram_receive_interval
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = interval;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn notify_workflow_runtime(&self) {
        self.state.batch3_state.bot.workflow_notify.notify_one();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn notify_limit_resume_loop(&self) {
        self.state.batch3_state.limit_resume_notify.notify_one();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn notify_webhook_wake_worker(&self) {
        self.state.batch3_state.bot.webhook_wake_notify.notify_one();
    }

    #[cfg(any(test, feature = "test-support"))]
    fn test_bot_chat_runtime(&self) -> Option<crate::bot_chat_runner::BotChatRuntime> {
        Some(crate::bot_chat_runner::BotChatRuntime {
            db: Arc::clone(self.state.db.as_ref()?),
            state: Arc::clone(&self.state.batch3_state.bot),
            realtime: Arc::clone(&self.state.batch4_state),
            data_dir: self.state.data_dir.as_ref()?.clone(),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn run_test_routine_scheduler_tick(
        &self,
        scheduler_state: &mut crate::schedule::RoutineSchedulerState,
        tick_now: i64,
    ) {
        if let Some(runtime) = self.test_bot_chat_runtime() {
            let rx = self.state.shutdown_tx.subscribe();
            crate::schedule::run_routine_scheduler_tick(
                &runtime,
                &self.state.power_gate,
                scheduler_state,
                tick_now,
                &rx,
            )
            .await;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn dispatch_test_gated_routine_run(
        &self,
        bot_id: &str,
        routine_id: &str,
        prompt: Option<String>,
        gate: crate::power_gate::BeforeDeliveryGate,
    ) -> Result<serde_json::Value, af_desk_db::DbError> {
        let rt = self.test_bot_chat_runtime().expect("runtime");
        crate::schedule::dispatch_bot_routine_run_inner(
            rt,
            bot_id.into(),
            routine_id.into(),
            prompt,
            Some(gate),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .await
    }

    pub fn mobile_session_count(&self) -> u32 {
        self.state.batch2_state.mobile_session_count()
    }

    /// Configures an in-process provider CLI binary override for isolated test runs.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_provider_bin(&self, bin: Option<PathBuf>) {
        if let Ok(mut guard) = self.state.batch3_state.env.test_provider_bin.lock() {
            *guard = bin;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn subagent_control(&self) -> &Arc<crate::subagent_control::SubagentControlCoordinator> {
        &self.state.batch3_state.session.subagent_control
    }

    /// Configures an in-process tool approval timeout override for isolated test runs.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_tool_approval_ttl(&self, ttl: Option<Duration>) {
        self.state
            .batch3_state
            .session
            .tool_approvals
            .set_ttl_override(ttl);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn hold_test_session_lock(
        &self,
        session_id: &str,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        self.state
            .batch3_state
            .session_lock(session_id)
            .lock_owned()
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_session_auto_retry_delays(&self, delays: Option<Vec<Duration>>) {
        *self
            .state
            .batch3_state
            .session
            .session_auto_retry_delays
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = delays;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_provider_exec_env(
        &self,
        env: Option<crate::providers::drivers::TestProviderExecEnv>,
    ) {
        *self
            .state
            .batch3_state
            .env
            .test_provider_exec_env
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = env;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_completion_checks_enabled(&self, enabled: bool) {
        self.state
            .batch3_state
            .completion_checks
            .set_capability_enabled(enabled);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_human_checks_enabled(&self, enabled: bool) {
        self.state
            .batch3_state
            .human_checks_enabled
            .store(enabled, std::sync::atomic::Ordering::Release);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_external_paired_bots_config(
        &self,
        config: crate::external_paired_bot::PairedBotConfig,
    ) -> Result<(), crate::external_paired_bot::PairedBotError> {
        self.state
            .batch3_state
            .external_paired_bots
            .set_config(config)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_utility_model_outcome(
        &self,
        outcome: Option<Result<String, &'static str>>,
    ) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        struct TestUtilityExec {
            calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
            outcome: Result<String, &'static str>,
        }
        impl crate::utility_model::UtilityModelExecutor for TestUtilityExec {
            fn execute<'a>(
                &'a self,
                _provider: &'a str,
                _model: Option<&'a str>,
                _request: &'a crate::utility_model::UtilityModelRequest,
            ) -> crate::utility_model::UtilityModelFuture<'a> {
                self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let res = match &self.outcome {
                    Ok(text) => Ok(text.clone()),
                    Err("timeout") => Err(crate::utility_model::UtilityModelError::Timeout),
                    Err(code) => Err(crate::utility_model::UtilityModelError::Failed(
                        (*code).to_string(),
                    )),
                };
                Box::pin(async move { res })
            }
        }
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let exec = outcome.map(|o| {
            Arc::new(TestUtilityExec {
                calls: Arc::clone(&calls),
                outcome: o,
            }) as Arc<dyn crate::utility_model::UtilityModelExecutor>
        });
        *self
            .state
            .batch3_state
            .session
            .test_utility_executor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = exec;
        calls
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_resolve_provider_binary(&self, bin_name: &str) -> Option<PathBuf> {
        let data_dir = self
            .state
            .data_dir
            .as_deref()
            .unwrap_or(&self.state.config.lock_home);
        let (home_dir, _) = crate::providers::drivers::resolve_provider_agy_home_and_env(
            &self.state.batch3_state.env,
            data_dir,
        );
        crate::providers::drivers::resolve_test_or_system_binary(
            &self.state.batch3_state.env,
            bin_name,
            &home_dir,
            Some("/bin:/usr/bin:/opt/homebrew/bin:/usr/local/bin"),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_resolved_agy_homes(&self) -> (String, String) {
        let db = self.state.db.as_ref().expect("sandbox db");
        let data_dir = self.state.data_dir.as_deref().expect("sandbox data_dir");
        let (session_env, _, _) =
            crate::session_runner::resolve_session_account_isolation_for_state(
                &self.state.batch3_state.env,
                db,
                data_dir,
                <crate::providers::agy::AgyAdapter as crate::providers::ProviderAdapter>::DESCRIPTOR.id,
                None,
                None,
            )
            .await
            .expect("resolve agy session account isolation");
        let bot_room_env = crate::session_runner::resolve_agy_env_for_session(
            &self.state.batch3_state.env,
            db,
            data_dir,
            None,
        )
        .await;
        (
            session_env.get("AGY_HOME").cloned().unwrap_or_default(),
            bot_room_env.get("AGY_HOME").cloned().unwrap_or_default(),
        )
    }

    /// Configures the periodic progress heartbeat interval for isolated test runs.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_progress_heartbeat_interval(&self, interval: Option<Duration>) {
        if let Ok(mut guard) = self
            .state
            .batch3_state
            .env
            .progress_heartbeat_interval
            .lock()
        {
            *guard = interval;
        }
    }

    /// Overrides reported free disk bytes on the server `DiskGuard` for isolated storage tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_disk_free_bytes(&self, bytes: Option<u64>) {
        self.state
            .batch3_state
            .disk_guard
            .set_override_free_bytes(bytes);
        self.state.host_resources.invalidate_cache();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_host_resources_snapshot(
        &self,
        snapshot: Option<af_protocol::host_mode::HostResourcesSnapshot>,
    ) {
        self.state
            .host_resources
            .set_test_snapshot_override(snapshot);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_local_servers(
        &self,
        servers: Option<Vec<af_protocol::host_mode::HostLocalServer>>,
    ) {
        self.state.host_resources.set_test_servers_override(servers);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_ws_reconcile_interval(&self, interval: Option<Duration>) {
        self.state.batch4_state.set_ws_reconcile_interval(interval);
    }

    #[cfg(test)]
    pub(crate) fn test_db(&self) -> Option<Arc<DeskDb>> {
        self.state.db.clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_delegation_poll_interval(&self, interval: Option<Duration>) {
        self.state
            .batch4_state
            .set_delegation_poll_interval(interval);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_af_abort_timings(
        &self,
        timeout: Option<Duration>,
        base_backoff_ms: Option<i64>,
    ) {
        self.state
            .batch4_state
            .set_af_abort_timings(timeout, base_backoff_ms);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_pm_work_busy_interval(&self, interval: Option<Duration>) {
        if let Ok(mut guard) = self.state.batch3_state.session.pm_work_busy_interval.lock() {
            *guard = interval;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_outbound_delivery_timings(
        &self,
        prepare_limit: Option<Duration>,
        container_check_pause: Option<Duration>,
    ) {
        if let Ok(mut guard) = self.state.batch3_state.outbound_prepare_limit.lock() {
            *guard = prepare_limit;
        }
        if let Ok(mut guard) = self
            .state
            .batch3_state
            .outbound_container_check_pause
            .lock()
        {
            *guard = container_check_pause;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_running_output_interval(&self, interval: Option<Duration>) {
        if let Ok(mut guard) = self
            .state
            .batch3_state
            .session
            .running_output_interval
            .lock()
        {
            *guard = interval;
        }
    }

    pub fn publish_frame(&self, frame: serde_json::Value) {
        self.state.batch4_state.publish_frame(frame);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn publish_computed_af_inbox(&self, items: Vec<af_desk_db::InboxItemRecord>) {
        self.state.batch4_state.publish_computed_af_inbox(items);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_test_qa_browser_bin(&self, bin: PathBuf) {
        self.state.set_test_qa_browser_bin(bin).await;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_test_live_browser_bin(&self, bin: Option<PathBuf>) {
        if let Some(manager) = &self.state.live_browser {
            manager.set_test_binary(bin).await;
        }
    }

    #[cfg(feature = "test-support")]
    pub fn allow_test_bot_fixture_port(&self, port: u16) {
        self.state.allow_test_bot_fixture_port(port);
    }

    #[cfg(feature = "test-support")]
    pub fn set_test_web_session_keystore(
        &self,
        keystore: Arc<dyn af_vault::keystore::MasterKeyStore>,
    ) {
        if let Some(manager) = &self.state.live_browser {
            manager.set_test_web_session_keystore(keystore);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_tailscale_bin(&self, bin: Option<PathBuf>) {
        self.state.tailscale_serve.set_test_binary(bin);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_attach_session_ttl(&self, ttl: Duration) {
        self.state.ssh_attach.set_session_ttl(ttl);
    }

    pub fn state(&self) -> Arc<ServerState> {
        Arc::clone(&self.state)
    }

    /// Configures isolated setup CLI probe paths and cache TTL for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_setup_probe_env(
        &self,
        env: Option<crate::setup_status::SetupProbeEnv>,
        ttl: Option<Duration>,
    ) {
        self.state
            .batch2_state
            .setup_status_cache
            .configure_for_test(env, ttl);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_provider_update_timeout(&self, timeout: Option<Duration>) {
        self.state.provider_update.set_timeout_override(timeout);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn provider_update_manager(&self) -> Arc<crate::provider_update::ProviderUpdateManager> {
        Arc::clone(&self.state.provider_update)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn trigger_provider_auto_update_tick(
        &self,
        provider: crate::providers::SupportedProvider,
    ) -> crate::provider_update::AutoUpdateTickOutcome {
        let db = self.state.db.as_ref().expect("server db");
        let data_dir = self.state.data_dir.as_deref().expect("server data_dir");
        self.state
            .provider_update
            .run_auto_update_tick_for_provider(crate::provider_update::AutoUpdateTickRequest {
                provider,
                db,
                data_dir,
                host_mode: self.state.host_state.current_mode(),
                host_mode_handle: Some(self.state.host_state.mode_handle()),
                setup_cache: &self.state.batch2_state.setup_status_cache,
                publish_credential: self.state.publish_credential.clone(),
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_provider_update_registry(
        &self,
        ov: Option<crate::provider_update::TestRegistryOverride>,
    ) {
        self.state
            .provider_update
            .set_registry_override_for_test(ov);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_provider_update_lookup_cache_config(
        &self,
        config: crate::provider_update::LookupCacheConfig,
    ) {
        self.state
            .provider_update
            .set_lookup_cache_config_for_test(config);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_provider_update_lookup_clock(
        &self,
        clock: Arc<dyn crate::provider_update::LookupClock>,
    ) {
        self.state.provider_update.set_lookup_clock_for_test(clock);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_provider_update_allow_cli_check(&self, allow: bool) {
        self.state
            .provider_update
            .set_allow_cli_check_for_test(allow);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_material_ref_guard_disabled(&self, disabled: bool) {
        self.state
            .batch2_state
            .set_test_material_ref_guard_disabled(disabled);
    }

    /// Returns the number of currently active turns tracked by the server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn active_turn_count(&self) -> usize {
        self.state
            .batch3_state
            .session
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Subscribes to realtime events broadcast by the server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn subscribe_realtime_events(
        &self,
    ) -> tokio::sync::broadcast::Receiver<crate::event_hub::RealtimeEvent> {
        self.state.batch4_state.subscribe()
    }

    pub fn factory_supervisor(&self) -> Option<Arc<FactorySupervisor>> {
        self.state.factory_supervisor.clone()
    }

    pub fn url(&self) -> String {
        let ip = self.local_addr.ip();
        if ip.is_ipv6() {
            format!("http://[{ip}]:{}", self.local_addr.port())
        } else {
            format!("http://{ip}:{}", self.local_addr.port())
        }
    }

    pub async fn wait(self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.task.await??;
        Ok(())
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn abort_for_test(self) {
        self.task.abort();
        let _ = self.task.await;
        if let Some(db) = &self.state.db {
            let _ = db.close();
        }
        if let Ok(mut guard) = self.state.lock.lock()
            && let Some(mut lock) = guard.take()
        {
            lock.release();
        }
    }
}

pub async fn bind_listener(host: &str, port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((host, port)).await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server(
    config: Config,
    resume_handler: Option<ResumeHandler>,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            af_attach_config: Some(AfAttachConfig::default()),
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(all(feature = "skills-sync", any(test, feature = "test-support")))]
pub async fn spawn_server_with_trust_anchors(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    trust_anchors: af_skills_sync::TrustAnchors,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        trust_anchors,
        SpawnServerExtras {
            af_attach_config: Some(AfAttachConfig::default()),
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_attach_config(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    af_attach_config: Option<AfAttachConfig>,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            af_attach_config,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_factory_ports(
    config: Config,
    ports: FactoryPorts,
    loop_config: FactoryLoopConfig,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        None,
        default_trust_anchors(),
        SpawnServerExtras {
            af_attach_config: None,
            factory_override: Some((ports, loop_config, false)),
            disable_af_projector: true,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_factory_ports_and_db_inbox(
    config: Config,
    github: Arc<dyn crate::factory::ports::GithubPort>,
    af: Arc<dyn crate::factory::ports::AfPort>,
    clock: Arc<dyn crate::factory::ports::FactoryClock>,
    loop_config: FactoryLoopConfig,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    let ports = FactoryPorts {
        github,
        af,
        clock,
        inbox: Arc::new(NoopInboxPort),
    };
    spawn_server_inner(
        config,
        None,
        default_trust_anchors(),
        SpawnServerExtras {
            af_attach_config: None,
            factory_override: Some((ports, loop_config, true)),
            disable_af_projector: true,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_tailscale_bin(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    test_tailscale_bin: Option<PathBuf>,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            test_tailscale_bin,
            af_attach_config: Some(AfAttachConfig::default()),
            ..SpawnServerExtras::default()
        },
    )
    .await
}

/// Spawns a server with explicit publish credential options.
#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_publish_credential(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    publish_credential: Option<PublishCredentialOptions>,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            publish_credential,
            af_attach_config: Some(AfAttachConfig::default()),
            ..SpawnServerExtras::default()
        },
    )
    .await
}

/// Spawns a server with isolated `HOME`, `PATH`, and optional live model discovery suppression for tests.
#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_isolated_discovery(
    config: Config,
    home: PathBuf,
    bin_dir: PathBuf,
    disable_live_discovery: bool,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        None,
        default_trust_anchors(),
        SpawnServerExtras {
            isolated_discovery: Some((home, bin_dir, disable_live_discovery)),
            af_attach_config: Some(AfAttachConfig::default()),
            disable_af_projector: true,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_isolated_server_with_attach_config(
    config: Config,
    home: PathBuf,
    bin_dir: PathBuf,
    af_attach_config: AfAttachConfig,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        None,
        default_trust_anchors(),
        SpawnServerExtras {
            isolated_discovery: Some((home, bin_dir, true)),
            af_attach_config: Some(af_attach_config),
            disable_af_projector: true,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_without_af_projector(
    config: Config,
    resume_handler: Option<ResumeHandler>,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            af_attach_config: Some(AfAttachConfig::default()),
            disable_af_projector: true,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_isolated(
    config: Config,
    home: PathBuf,
    bin_dir: PathBuf,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        None,
        default_trust_anchors(),
        SpawnServerExtras {
            isolated_discovery: Some((home, bin_dir, true)),
            af_attach_config: None,
            disable_af_projector: true,
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_personal_release_manifest(
    config: Config,
    home: PathBuf,
    bin_dir: PathBuf,
    manifest_json: String,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        None,
        default_trust_anchors(),
        SpawnServerExtras {
            isolated_discovery: Some((home, bin_dir, true)),
            af_attach_config: Some(AfAttachConfig::default()),
            disable_af_projector: true,
            test_hooks: FromConfigTestHooks {
                personal_release_manifest: Some(manifest_json),
                ..FromConfigTestHooks::default()
            },
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_attach_and_projection_poll(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    af_attach_config: Option<AfAttachConfig>,
    projection_poll_interval: Duration,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            af_attach_config,
            test_hooks: FromConfigTestHooks {
                projection_poll_interval: Some(projection_poll_interval),
                ..FromConfigTestHooks::default()
            },
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_server_with_delegation_poll_interval(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    delegation_poll_interval: Duration,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    spawn_server_inner(
        config,
        resume_handler,
        default_trust_anchors(),
        SpawnServerExtras {
            test_hooks: FromConfigTestHooks {
                delegation_poll_interval: Some(delegation_poll_interval),
                ..FromConfigTestHooks::default()
            },
            ..SpawnServerExtras::default()
        },
    )
    .await
}

#[derive(Default)]
struct FromConfigTestHooks {
    #[cfg(any(test, feature = "test-support"))]
    personal_release_manifest: Option<String>,
    #[cfg(any(test, feature = "test-support"))]
    delegation_poll_interval: Option<Duration>,
    #[cfg(any(test, feature = "test-support"))]
    projection_poll_interval: Option<Duration>,
}

#[derive(Default)]
struct FromConfigOptions {
    isolated_discovery: Option<(PathBuf, PathBuf, bool)>,
    publish_credential_override: Option<PublishCredentialOptions>,
    #[cfg(any(test, feature = "test-support"))]
    test_tailscale_bin: Option<PathBuf>,
    test_hooks: FromConfigTestHooks,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct SpawnServerExtras {
    isolated_discovery: Option<(PathBuf, PathBuf, bool)>,
    publish_credential: Option<PublishCredentialOptions>,
    test_tailscale_bin: Option<PathBuf>,
    af_attach_config: Option<AfAttachConfig>,
    factory_override: Option<(FactoryPorts, FactoryLoopConfig, bool)>,
    disable_af_projector: bool,
    test_hooks: FromConfigTestHooks,
}

#[cfg(any(test, feature = "test-support"))]
async fn spawn_server_inner(
    config: Config,
    resume_handler: Option<ResumeHandler>,
    trust_anchors: TrustAnchorsArg,
    extras: SpawnServerExtras,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    crate::features::af_cli::tamper_verdict_gate::capture_original_path();
    let listener = bind_listener(&config.host, config.port).await?;
    let local_addr = listener.local_addr()?;
    let mut inner_state = ServerState::from_config_inner(
        config,
        BoundListenAddr {
            ip: Some(local_addr.ip()),
            port: local_addr.port(),
        },
        resume_handler,
        trust_anchors,
        FromConfigOptions {
            isolated_discovery: extras.isolated_discovery,
            publish_credential_override: extras.publish_credential,
            test_tailscale_bin: extras.test_tailscale_bin,
            test_hooks: extras.test_hooks,
        },
    )
    .await?;
    if extras.disable_af_projector {
        inner_state.af_projector = None;
    }
    inner_state.init_af_attach(extras.af_attach_config);
    inner_state.init_factory_supervisor(extras.factory_override);
    let state = Arc::new(inner_state);
    if let Err(err) = ServerState::start_ingresses(&state).await {
        if let Some(factory) = &state.factory_supervisor {
            factory.shutdown().await;
        }
        if let Some(attach) = &state.af_attach {
            attach.shutdown().await;
        }
        if let Some(projector) = &state.af_projector {
            projector.shutdown().await;
        }
        state.remote_relay_egress.shutdown().await;
        state.ssh_attach.shutdown().await;
        state.tailscale_serve.shutdown().await;
        state.release_lock();
        return Err(Box::new(err));
    }
    let server_state = Arc::clone(&state);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        serve_with_shutdown(listener, server_state, async {
            let _ = shutdown_rx.await;
        })
        .await
    });
    Ok(RunningServer {
        local_addr,
        state,
        shutdown_tx: Some(shutdown_tx),
        task,
    })
}

pub struct ShutdownSignals {
    #[cfg(unix)]
    sigterm: tokio::signal::unix::Signal,
    #[cfg(unix)]
    sigint: tokio::signal::unix::Signal,
}

impl ShutdownSignals {
    pub fn register() -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                sigterm: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
                sigint: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    pub async fn recv(&mut self) {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.sigterm.recv() => {}
                _ = self.sigint.recv() => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

pub async fn serve_with_signals(
    listener: TcpListener,
    state: Arc<ServerState>,
    mut signals: ShutdownSignals,
) -> Result<(), std::io::Error> {
    serve_with_shutdown(listener, state, signals.recv()).await
}

async fn serve_with_shutdown<F>(
    listener: TcpListener,
    state: Arc<ServerState>,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()>,
{
    serve_with_shutdown_limit(listener, state, MAX_CONCURRENT_CONNECTIONS, shutdown).await
}

pub async fn serve_with_shutdown_limit<F>(
    listener: TcpListener,
    state: Arc<ServerState>,
    max_connections: usize,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()>,
{
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let mut resume_deadline_rx = state.resume_deadline_tx.subscribe();
    let mut resume_deadline = *resume_deadline_rx.borrow();
    let mut join_set = JoinSet::new();
    let conn_semaphore = Arc::new(tokio::sync::Semaphore::new(max_connections.max(1)));
    tokio::pin!(shutdown);
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = &mut shutdown => {
                let _ = state.shutdown_tx.send(true);
                break;
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            changed = resume_deadline_rx.changed() => {
                if changed.is_ok() && resume_deadline.is_none() {
                    resume_deadline = *resume_deadline_rx.borrow();
                }
            }
            _ = async {
                match resume_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            }, if resume_deadline.is_some() => {
                let _ = state.shutdown_tx.send(true);
                break;
            }
            Some(_) = join_set.join_next(), if !join_set.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                dispatch_accepted_stream(
                    stream,
                    peer_addr.ip(),
                    &state,
                    &conn_semaphore,
                    &mut join_set,
                );
            }
        }
    }
    let drain_res = tokio::time::timeout(DRAIN_CONNECTIONS_TIMEOUT, async {
        while join_set.join_next().await.is_some() {}
    })
    .await;
    if drain_res.is_err() {
        join_set.abort_all();
        while join_set.join_next().await.is_some() {}
    }
    state.batch3_state.completion_checks.shutdown().await;
    if let Some(factory) = &state.factory_supervisor {
        factory.shutdown().await;
    }
    if let Some(attach) = &state.af_attach {
        attach.shutdown().await;
    }
    if let Some(projector) = &state.af_projector {
        projector.shutdown().await;
    }
    if let Some(manager) = &state.qa_browser {
        manager.shutdown().await;
    }
    if let Some(manager) = &state.live_browser {
        manager.shutdown().await;
    }
    state.batch3_state.live_surfaces.shutdown().await;
    state.batch3_state.work_tasks().stopped().await;
    state.lsp_manager.shutdown().await;
    state.batch4_state.pty_sessions.shutdown_all().await;
    state.computer_use.terminate_all_helpers().await;
    state.provider_update.shutdown().await;
    state
        .batch2_state
        .provider_login_sessions
        .shutdown_async()
        .await;
    state.remote_relay_egress.shutdown().await;
    state.ssh_attach.shutdown().await;
    state.tailscale_serve.shutdown().await;
    state.release_lock();
    Ok(())
}

pub async fn serve_ingress_listener(
    listener: TcpListener,
    state: Arc<ServerState>,
    ingress_mode: IngressMode,
    max_connections: usize,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut server_shutdown_rx = state.shutdown_tx.subscribe();
    let (conn_stop_tx, _) = watch::channel(false);
    let mut join_set = JoinSet::new();
    let conn_semaphore = Arc::new(tokio::sync::Semaphore::new(max_connections.max(1)));
    loop {
        if *stop_rx.borrow() || *server_shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break;
                }
            }
            changed = server_shutdown_rx.changed() => {
                if changed.is_err() || *server_shutdown_rx.borrow() {
                    break;
                }
            }
            Some(_) = join_set.join_next(), if !join_set.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                dispatch_accepted_stream_with_mode(
                    stream,
                    peer_addr.ip(),
                    &state,
                    &conn_semaphore,
                    &mut join_set,
                    conn_stop_tx.subscribe(),
                    ingress_mode.clone(),
                );
            }
        }
    }
    let _ = conn_stop_tx.send(true);
    let drain_res = tokio::time::timeout(DRAIN_CONNECTIONS_TIMEOUT, async {
        while join_set.join_next().await.is_some() {}
    })
    .await;
    if drain_res.is_err() {
        join_set.abort_all();
        while join_set.join_next().await.is_some() {}
    }
}

pub fn dispatch_accepted_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer_ip: IpAddr,
    state: &Arc<ServerState>,
    conn_semaphore: &Arc<tokio::sync::Semaphore>,
    join_set: &mut JoinSet<()>,
) {
    dispatch_accepted_stream_with_mode(
        stream,
        peer_ip,
        state,
        conn_semaphore,
        join_set,
        state.shutdown_tx.subscribe(),
        IngressMode::Local,
    );
}

pub fn dispatch_accepted_stream_with_mode<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer_ip: IpAddr,
    state: &Arc<ServerState>,
    conn_semaphore: &Arc<tokio::sync::Semaphore>,
    join_set: &mut JoinSet<()>,
    conn_shutdown: watch::Receiver<bool>,
    ingress_mode: IngressMode,
) {
    let Ok(permit) = conn_semaphore.clone().try_acquire_owned() else {
        drop(stream);
        return;
    };
    if !is_loopback_ip(peer_ip) {
        join_set.spawn(async move {
            let _permit = permit;
            write_forbidden_network_and_shutdown(stream).await;
        });
        return;
    }
    let conn_state = Arc::clone(state);
    join_set.spawn(async move {
        let _permit = permit;
        handle_connection_with_mode(stream, peer_ip, conn_state, conn_shutdown, ingress_mode).await;
    });
}

async fn write_raw_http_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    response: Response<Full<Bytes>>,
) -> std::io::Result<()> {
    let (parts, body) = response.into_parts();
    let body_bytes = body.into_inner().unwrap_or_default();
    let reason = parts.status.canonical_reason().unwrap_or("");
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", parts.status.as_u16()).into_bytes();
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "content-length" || lower == "transfer-encoding" || lower == "connection" {
            continue;
        }
        head.extend_from_slice(name.as_str().as_bytes());
        head.extend_from_slice(b": ");
        head.extend_from_slice(value.as_bytes());
        head.extend_from_slice(b"\r\n");
    }
    head.extend_from_slice(format!("content-length: {}\r\n", body_bytes.len()).as_bytes());
    head.extend_from_slice(b"connection: close\r\n\r\n");
    stream.write_all(&head).await?;
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    stream.flush().await
}

async fn write_forbidden_network_and_shutdown<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S) {
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        write_raw_http_response(&mut stream, forbidden_network_response()),
    )
    .await;
    let _ = stream.shutdown().await;
}

struct AuthParts {
    set_cookie: Option<String>,
    strip_query_token: bool,
    resolved_path: String,
    decoded_path: String,
    proxy_only: bool,
    attach_session: Option<VerifiedAttachSession>,
    actor: String,
}

enum FramingState {
    Head {
        buf: Vec<u8>,
    },
    SkipFixed {
        remaining: usize,
    },
    ChunkSizeLine {
        req_id: u64,
        line: Vec<u8>,
        acc: u64,
    },
    ChunkData {
        req_id: u64,
        remaining: u64,
        acc: u64,
    },
    ChunkTrailers {
        line_len: usize,
    },
    Disabled,
}

struct WireFramingTracker {
    state: FramingState,
    next_req_id: u64,
    chunk_sizes: Arc<Mutex<ChunkSizeTracker>>,
    framing_active: Arc<AtomicBool>,
}

impl WireFramingTracker {
    pub fn new(chunk_sizes: Arc<Mutex<ChunkSizeTracker>>, framing_active: Arc<AtomicBool>) -> Self {
        Self {
            state: FramingState::Head { buf: Vec::new() },
            next_req_id: 0,
            chunk_sizes,
            framing_active,
        }
    }

    fn record_chunk_size(&self, req_id: u64, total: u64) {
        if let Ok(mut guard) = self.chunk_sizes.lock() {
            guard.declared_chunks.insert(req_id, total);
        }
    }

    fn feed(&mut self, input: &[u8]) -> bool {
        let mut cursor = 0usize;
        let mut changed = false;
        while cursor < input.len() && self.framing_active.load(Ordering::Relaxed) {
            match &mut self.state {
                FramingState::Disabled => break,
                FramingState::SkipFixed { remaining } => {
                    let take = (*remaining).min(input.len() - cursor);
                    *remaining -= take;
                    cursor += take;
                    if *remaining == 0 {
                        self.state = FramingState::Head { buf: Vec::new() };
                    }
                }
                FramingState::ChunkData {
                    req_id,
                    remaining,
                    acc,
                } => {
                    let req_id = *req_id;
                    let acc = *acc;
                    let take = (*remaining).min((input.len() - cursor) as u64) as usize;
                    *remaining -= take as u64;
                    cursor += take;
                    if *remaining == 0 {
                        self.state = FramingState::ChunkSizeLine {
                            req_id,
                            line: Vec::new(),
                            acc,
                        };
                    }
                }
                FramingState::ChunkTrailers { line_len } => {
                    let byte = input[cursor];
                    cursor += 1;
                    if byte == b'\n' {
                        if *line_len == 0 {
                            self.state = FramingState::Head { buf: Vec::new() };
                        } else {
                            *line_len = 0;
                        }
                    } else if byte != b'\r' {
                        *line_len += 1;
                        if *line_len > MAX_HEADER_BYTES {
                            self.state = FramingState::Disabled;
                        }
                    }
                }
                FramingState::ChunkSizeLine { req_id, line, acc } => {
                    if let Some(nl_rel) = input[cursor..].iter().position(|&b| b == b'\n') {
                        if line.len().saturating_add(nl_rel) > MAX_HEADER_BYTES {
                            self.state = FramingState::Disabled;
                            continue;
                        }
                        line.extend_from_slice(&input[cursor..cursor + nl_rel]);
                        cursor += nl_rel + 1;
                        let req_id = *req_id;
                        let prev_acc = *acc;
                        let trimmed = line
                            .strip_suffix(b"\r")
                            .unwrap_or(line.as_slice())
                            .split(|&b| b == b';')
                            .next()
                            .unwrap_or(&[]);
                        let Ok(hex) = std::str::from_utf8(trimmed) else {
                            self.state = FramingState::Disabled;
                            continue;
                        };
                        let hex = hex.trim_matches(|c: char| matches!(c, ' ' | '\t'));
                        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                            self.state = FramingState::Disabled;
                            continue;
                        }
                        let chunk_sz = u64::from_str_radix(hex, 16).unwrap_or(u64::MAX);
                        if chunk_sz == 0 {
                            self.state = FramingState::ChunkTrailers { line_len: 0 };
                        } else {
                            let next_acc = prev_acc.saturating_add(chunk_sz);
                            self.record_chunk_size(req_id, next_acc);
                            changed = true;
                            self.state = FramingState::ChunkData {
                                req_id,
                                remaining: chunk_sz.saturating_add(2),
                                acc: next_acc,
                            };
                        }
                    } else {
                        let rem = input.len() - cursor;
                        if line.len().saturating_add(rem) > MAX_HEADER_BYTES {
                            self.state = FramingState::Disabled;
                        } else {
                            line.extend_from_slice(&input[cursor..]);
                        }
                        cursor = input.len();
                    }
                }
                FramingState::Head { buf } => {
                    let prev_len = buf.len();
                    let take = (MAX_HEADER_BYTES + 4)
                        .saturating_sub(prev_len)
                        .min(input.len() - cursor);
                    buf.extend_from_slice(&input[cursor..cursor + take]);
                    cursor += take;
                    let mut crlf_skip = 0usize;
                    while buf[crlf_skip..].starts_with(b"\r\n") {
                        crlf_skip += 2;
                    }
                    if crlf_skip > 0 {
                        buf.drain(..crlf_skip);
                    }
                    let search_start = prev_len.saturating_sub(crlf_skip + 3);
                    if let Some(rel) = buf[search_start..]
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                    {
                        let head_end = search_start + rel + 4;
                        let tail_len = buf.len() - head_end;
                        let (is_chunked, cl) = parse_wire_head_framing(&buf[..head_end - 4]);
                        cursor -= tail_len;
                        let req_id = self.next_req_id;
                        self.next_req_id += 1;
                        if is_chunked {
                            self.record_chunk_size(req_id, 0);
                            changed = true;
                            self.state = FramingState::ChunkSizeLine {
                                req_id,
                                line: Vec::new(),
                                acc: 0,
                            };
                        } else if let Some(len) = cl.filter(|&n| n > 0) {
                            self.state = FramingState::SkipFixed { remaining: len };
                        } else {
                            self.state = FramingState::Head { buf: Vec::new() };
                        }
                    } else if buf.len() > MAX_HEADER_BYTES {
                        self.state = FramingState::Disabled;
                    }
                }
            }
        }
        changed
    }
}

fn trim_ascii_ows(mut slice: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = slice.split_first() {
        if matches!(b, b' ' | b'\t' | b'\r') {
            slice = rest;
        } else {
            break;
        }
    }
    while let Some((&b, rest)) = slice.split_last() {
        if matches!(b, b' ' | b'\t' | b'\r') {
            slice = rest;
        } else {
            break;
        }
    }
    slice
}

fn parse_wire_head_framing(head: &[u8]) -> (bool, Option<usize>) {
    let mut lines = head.split(|&b| b == b'\n');
    let _ = lines.next();
    let mut is_chunked = false;
    let mut content_length = None;
    for raw_line in lines {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = trim_ascii_ows(&line[..colon]);
        let val = trim_ascii_ows(&line[colon + 1..]);
        if name.eq_ignore_ascii_case(b"transfer-encoding") {
            if val
                .split(|&b| b == b',')
                .any(|tok| trim_ascii_ows(tok).eq_ignore_ascii_case(b"chunked"))
            {
                is_chunked = true;
            }
        } else if name.eq_ignore_ascii_case(b"content-length")
            && let Ok(s) = std::str::from_utf8(val)
            && let Ok(n) = s.parse::<usize>()
        {
            content_length = Some(n);
        }
    }
    (is_chunked, content_length)
}

struct ProxyStream<S> {
    rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
    pending_read: Bytes,
    write_half: WriteHalf<S>,
    pre_response_1xx: PreResponse1xx,
    pending_pre_write: Bytes,
    reader_task: Option<tokio::task::JoinHandle<()>>,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> ProxyStream<S> {
    pub fn new(
        stream: S,
        pre_response_1xx: PreResponse1xx,
        framing_active: Arc<AtomicBool>,
    ) -> (Self, watch::Receiver<bool>, ChunkSizeWatch) {
        let (mut read_half, write_half) = tokio::io::split(stream);
        let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
        let (peer_closed_tx, peer_closed_rx) = watch::channel(false);
        let (chunk_watch_tx, chunk_watch_rx) = watch::channel(0u64);
        let chunk_sizes = Arc::new(Mutex::new(ChunkSizeTracker::default()));
        let tracker = WireFramingTracker::new(Arc::clone(&chunk_sizes), framing_active);
        let reader_task = tokio::spawn(async move {
            let mut tracker = tracker;
            let mut readahead: VecDeque<Bytes> = VecDeque::new();
            let mut readahead_bytes = 0usize;
            let mut eof_or_err: Option<Option<std::io::Error>> = None;
            let mut buf = [0u8; 4096];
            loop {
                if let Some(done) = eof_or_err.as_ref()
                    && readahead.is_empty()
                {
                    if let Some(err) = done.as_ref() {
                        let cloned = std::io::Error::new(err.kind(), err.to_string());
                        let _ = tx.send(Err(cloned)).await;
                    }
                    break;
                }
                let can_read_more =
                    eof_or_err.is_none() && readahead_bytes < MAX_PIPELINED_READAHEAD;
                if readahead.is_empty() && can_read_more {
                    match read_half.read(&mut buf).await {
                        Ok(0) => {
                            let _ = peer_closed_tx.send(true);
                            eof_or_err = Some(None);
                        }
                        Ok(n) => {
                            let chunk = Bytes::copy_from_slice(&buf[..n]);
                            if tracker.feed(&chunk) {
                                let next = chunk_watch_tx.borrow().wrapping_add(1);
                                let _ = chunk_watch_tx.send(next);
                            }
                            match tx.try_send(Ok(chunk)) {
                                Ok(()) => {}
                                Err(mpsc::error::TrySendError::Full(Ok(chunk))) => {
                                    readahead_bytes += chunk.len();
                                    readahead.push_back(chunk);
                                }
                                Err(mpsc::error::TrySendError::Full(Err(_)))
                                | Err(mpsc::error::TrySendError::Closed(_)) => break,
                            }
                        }
                        Err(err) => {
                            let _ = peer_closed_tx.send(true);
                            eof_or_err = Some(Some(err));
                        }
                    }
                    continue;
                }
                tokio::select! {
                    permit_res = tx.reserve(), if !readahead.is_empty() => {
                        match permit_res {
                            Ok(permit) => {
                                if let Some(chunk) = readahead.pop_front() {
                                    readahead_bytes -= chunk.len();
                                    permit.send(Ok(chunk));
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    read_res = read_half.read(&mut buf), if can_read_more => {
                        match read_res {
                            Ok(0) => {
                                let _ = peer_closed_tx.send(true);
                                eof_or_err = Some(None);
                            }
                            Ok(n) => {
                                let chunk = Bytes::copy_from_slice(&buf[..n]);
                                if tracker.feed(&chunk) {
                                    let next = chunk_watch_tx.borrow().wrapping_add(1);
                                    let _ = chunk_watch_tx.send(next);
                                }
                                readahead_bytes += chunk.len();
                                readahead.push_back(chunk);
                            }
                            Err(err) => {
                                let _ = peer_closed_tx.send(true);
                                eof_or_err = Some(Some(err));
                            }
                        }
                    }
                }
            }
        });
        let chunk_watch = ChunkSizeWatch {
            tracker: chunk_sizes,
            watch_rx: chunk_watch_rx,
        };
        let proxy = Self {
            rx,
            pending_read: Bytes::new(),
            write_half,
            pre_response_1xx,
            pending_pre_write: Bytes::new(),
            reader_task: Some(reader_task),
        };
        (proxy, peer_closed_rx, chunk_watch)
    }

    fn poll_flush_pre_response(&mut self, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        loop {
            if self.pending_pre_write.is_empty() {
                let next = self
                    .pre_response_1xx
                    .lock()
                    .ok()
                    .and_then(|mut q| q.pop_front());
                let Some(bytes) = next else {
                    return Poll::Ready(Ok(()));
                };
                self.pending_pre_write = bytes;
            }
            while !self.pending_pre_write.is_empty() {
                let n =
                    ready!(Pin::new(&mut self.write_half).poll_write(cx, &self.pending_pre_write))?;
                if n == 0 {
                    return Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "failed to write pre-response informational headers",
                    )));
                }
                self.pending_pre_write.advance(n);
            }
        }
    }
}

impl<S> Drop for ProxyStream<S> {
    fn drop(&mut self) {
        if let Some(task) = self.reader_task.take() {
            task.abort();
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> AsyncRead for ProxyStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.pending_read.is_empty() {
            match ready!(self.rx.poll_recv(cx)) {
                Some(Ok(bytes)) => {
                    self.pending_read = bytes;
                }
                Some(Err(err)) => return Poll::Ready(Err(err)),
                None => return Poll::Ready(Ok(())),
            }
        }
        let take = self.pending_read.len().min(buf.remaining());
        buf.put_slice(&self.pending_read[..take]);
        self.pending_read.advance(take);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> AsyncWrite for ProxyStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        ready!(self.poll_flush_pre_response(cx))?;
        Pin::new(&mut self.write_half).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        ready!(self.poll_flush_pre_response(cx))?;
        Pin::new(&mut self.write_half).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        ready!(self.poll_flush_pre_response(cx))?;
        Pin::new(&mut self.write_half).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        ready!(self.poll_flush_pre_response(cx))?;
        Pin::new(&mut self.write_half).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.write_half.is_write_vectored()
    }
}

struct LifecycleCall {
    parts: http::request::Parts,
    body: Incoming,
    peer_ip: IpAddr,
    req_id: u64,
    chunk_watch: ChunkSizeWatch,
    max_body_bytes: usize,
    decoded_path: String,
    set_cookie: Option<String>,
    strip_query_token: bool,
    proxy_only: bool,
    csp_host: Option<String>,
    skip_csp: bool,
    ingress_mode: IngressMode,
    tailscale_authenticated: bool,
    attach_session: Option<VerifiedAttachSession>,
    actor: String,
    is_resume_call: bool,
    is_shutdown_call: bool,
    reply_tx: oneshot::Sender<Result<Response<BoxBody>, std::io::Error>>,
}

async fn run_lifecycle_call(
    call: LifecycleCall,
    state: &Arc<ServerState>,
) -> Result<Response<BoxBody>, std::io::Error> {
    let csp_host_ref = call.csp_host.as_deref();
    let body_bytes = match read_bounded_body(
        &call.parts.headers,
        call.body,
        call.max_body_bytes,
        csp_host_ref,
        call.skip_csp,
        Some((call.req_id, &call.chunk_watch)),
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(err_resp) => {
            call.chunk_watch.prune_before(call.req_id + 1);
            return Ok(*err_resp);
        }
    };
    call.chunk_watch.prune_before(call.req_id + 1);
    if !call.proxy_only
        && let Some(logger) = &state.shadow_logger
    {
        logger
            .log_request(
                call.parts.method.as_str(),
                &call.parts.uri,
                &call.parts.headers,
                &body_bytes,
            )
            .await;
    }
    let args = OwnedDispatchArgs {
        parts: call.parts,
        body_bytes,
        peer_ip: if matches!(call.ingress_mode, IngressMode::EncryptedRemote { .. }) {
            None
        } else {
            Some(call.peer_ip)
        },
        decoded_path: call.decoded_path,
        set_cookie: call.set_cookie,
        strip_query_token: call.strip_query_token,
        proxy_only: call.proxy_only,
        csp_host: call.csp_host,
        skip_csp: call.skip_csp,
        ingress_mode: call.ingress_mode,
        tailscale_authenticated: call.tailscale_authenticated,
        attach_session: call.attach_session,
        actor: call.actor,
        is_resume_call: call.is_resume_call,
        is_shutdown_call: call.is_shutdown_call,
        peer_closed: None,
    };
    dispatch_and_apply_lifecycle(args, state).await
}

struct ConnCtx {
    state: Arc<ServerState>,
    peer_ip: IpAddr,
    ingress_mode: IngressMode,
    peer_closed: watch::Receiver<bool>,
    chunk_watch: ChunkSizeWatch,
    framing_active: Arc<AtomicBool>,
    pre_response_1xx: PreResponse1xx,
    ws_tunnel_tx: mpsc::UnboundedSender<WsTunnel>,
    native_ws_tx: mpsc::UnboundedSender<NativeWsFuture>,
    body_drain_tx: mpsc::UnboundedSender<(Incoming, usize)>,
    lifecycle_tx: mpsc::UnboundedSender<LifecycleCall>,
    req_seq: Arc<AtomicU64>,
}

async fn wait_for_shutdown_signal(shutdown_rx: &mut watch::Receiver<bool>) {
    if *shutdown_rx.borrow() {
        return;
    }
    loop {
        if shutdown_rx.changed().await.is_err() || *shutdown_rx.borrow() {
            return;
        }
    }
}

pub async fn handle_connection<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer_ip: IpAddr,
    state: Arc<ServerState>,
    shutdown_rx: watch::Receiver<bool>,
) {
    handle_connection_with_mode(stream, peer_ip, state, shutdown_rx, IngressMode::Local).await;
}

pub async fn handle_connection_with_mode<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer_ip: IpAddr,
    state: Arc<ServerState>,
    mut shutdown_rx: watch::Receiver<bool>,
    ingress_mode: IngressMode,
) {
    if !is_loopback_ip(peer_ip) {
        write_forbidden_network_and_shutdown(stream).await;
        return;
    }

    let pre_response_1xx: PreResponse1xx = Arc::new(Mutex::new(VecDeque::new()));
    let framing_active = Arc::new(AtomicBool::new(true));
    let (proxy_stream, peer_closed, chunk_watch) = ProxyStream::new(
        stream,
        Arc::clone(&pre_response_1xx),
        Arc::clone(&framing_active),
    );
    let (ws_tunnel_tx, mut ws_tunnel_rx) = mpsc::unbounded_channel();
    let (native_ws_tx, mut native_ws_rx) = mpsc::unbounded_channel();
    let (body_drain_tx, mut body_drain_rx) = mpsc::unbounded_channel();
    let (lifecycle_tx, mut lifecycle_rx) = mpsc::unbounded_channel::<LifecycleCall>();
    let req_seq = Arc::new(AtomicU64::new(0));

    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .max_buf_size(MAX_HEADER_BYTES)
        .max_header_size(MAX_HEADER_BYTES)
        .max_headers(MAX_HEADERS)
        .header_read_timeout(HEADER_READ_TIMEOUT)
        .preserve_header_case(true)
        .keep_alive(true)
        .timer(TokioTimer::new());

    let service_state = Arc::clone(&state);
    let personal_connection = crate::personal_access::PersonalConnection(uuid::Uuid::new_v4());
    let service = hyper::service::service_fn(move |mut req: Request<Incoming>| {
        req.extensions_mut().insert(personal_connection);
        let req_id = req_seq.fetch_add(1, Ordering::Relaxed);
        let ctx = ConnCtx {
            state: Arc::clone(&service_state),
            peer_ip,
            ingress_mode: ingress_mode.clone(),
            peer_closed: peer_closed.clone(),
            chunk_watch: chunk_watch.clone(),
            framing_active: Arc::clone(&framing_active),
            pre_response_1xx: Arc::clone(&pre_response_1xx),
            ws_tunnel_tx: ws_tunnel_tx.clone(),
            native_ws_tx: native_ws_tx.clone(),
            body_drain_tx: body_drain_tx.clone(),
            lifecycle_tx: lifecycle_tx.clone(),
            req_seq: Arc::clone(&req_seq),
        };
        dispatch_service_request(req, req_id, ctx)
    });
    let conn = builder
        .serve_connection(TokioIo::new(proxy_stream), service)
        .with_upgrades();
    tokio::pin!(conn);

    let mut active_drain: Option<Pin<Box<dyn Future<Output = ()> + Send>>> = None;
    let mut active_lifecycle: Option<Pin<Box<dyn Future<Output = ()> + Send>>> = None;
    let mut graceful_sent = false;
    loop {
        if *shutdown_rx.borrow() && !graceful_sent {
            conn.as_mut().graceful_shutdown();
            graceful_sent = true;
        }
        tokio::select! {
            res = &mut conn => {
                let _ = res;
                break;
            }
            Some((body, limit)) = body_drain_rx.recv() => {
                active_drain = Some(Box::pin(drain_get_head_body(body, limit)));
            }
            _ = async {
                match active_drain.as_mut() {
                    Some(fut) => fut.await,
                    None => std::future::pending::<()>().await,
                }
            }, if active_drain.is_some() => {
                active_drain = None;
            }
            Some(mut call) = lifecycle_rx.recv() => {
                let lc_state = Arc::clone(&state);
                active_lifecycle = Some(Box::pin(async move {
                    let reply_tx = std::mem::replace(&mut call.reply_tx, oneshot::channel().0);
                    let resp = run_lifecycle_call(call, &lc_state).await;
                    let _ = reply_tx.send(resp);
                }));
            }
            _ = async {
                match active_lifecycle.as_mut() {
                    Some(fut) => fut.await,
                    None => std::future::pending::<()>().await,
                }
            }, if active_lifecycle.is_some() => {
                active_lifecycle = None;
            }
            changed = shutdown_rx.changed(), if !graceful_sent => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    conn.as_mut().graceful_shutdown();
                    graceful_sent = true;
                }
            }
        }
    }

    if let Some(fut) = active_lifecycle.take() {
        fut.await;
    }
    while let Ok(mut call) = lifecycle_rx.try_recv() {
        let reply_tx = std::mem::replace(&mut call.reply_tx, oneshot::channel().0);
        let resp = run_lifecycle_call(call, &state).await;
        let _ = reply_tx.send(resp);
    }

    if let Ok(tunnel) = ws_tunnel_rx.try_recv()
        && !*shutdown_rx.borrow()
    {
        tokio::select! {
            _ = tunnel.run() => {}
            _ = wait_for_shutdown_signal(&mut shutdown_rx) => {}
        }
    } else if let Ok(ws_fut) = native_ws_rx.try_recv()
        && !*shutdown_rx.borrow()
    {
        tokio::select! {
            _ = ws_fut => {}
            _ = wait_for_shutdown_signal(&mut shutdown_rx) => {}
        }
    }
}

fn has_valid_host_headers(parts: &http::request::Parts, is_ws_upgrade: bool) -> bool {
    if !parts.headers.contains_key(HOST) {
        return parts.version != Version::HTTP_11;
    }
    if is_ws_upgrade {
        return first_host_header(&parts.headers).is_some_and(|h| is_valid_http_host(&h));
    }
    parts.headers.get_all(HOST).iter().all(|val| {
        val.to_str()
            .ok()
            .map(|s| s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n')))
            .is_some_and(is_valid_http_host)
    })
}

fn with_close_header(mut resp: Response<BoxBody>) -> Response<BoxBody> {
    resp.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    resp
}

fn finalize_local_response(resp: Response<Full<Bytes>>, is_head: bool) -> Response<BoxBody> {
    let guarded = crate::auth::enforce_cors_credentials_guard(resp);
    if is_head {
        empty_boxed_response(guarded)
    } else {
        boxed_response(guarded)
    }
}

fn ws_rejected_response(resp: Response<BoxBody>, is_head: bool) -> Response<BoxBody> {
    let mut out = empty_boxed_response(crate::auth::enforce_cors_credentials_guard(resp));
    if is_head {
        out.headers_mut()
            .insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    }
    with_close_header(out)
}

fn ws_capability_rejected_response(resp: Response<BoxBody>, is_head: bool) -> Response<BoxBody> {
    if is_head {
        return ws_rejected_response(resp, is_head);
    }
    with_close_header(crate::auth::enforce_cors_credentials_guard(resp))
}

fn resolve_max_body_bytes(method: &Method, auth_parts: &AuthParts, has_upstream: bool) -> usize {
    if is_mcp_path(&auth_parts.decoded_path) {
        MCP_BODY_LIMIT_BYTES
    } else if auth_parts.proxy_only && has_upstream {
        ATTACHMENT_API_BODY_LIMIT_BYTES
    } else if auth_parts.decoded_path == "/api" || auth_parts.decoded_path.starts_with("/api/") {
        resolve_api_body_limit(method, &auth_parts.resolved_path)
    } else {
        ATTACHMENT_API_BODY_LIMIT_BYTES
    }
}

fn dispatch_service_request(
    req: Request<Incoming>,
    req_id: u64,
    ctx: ConnCtx,
) -> Pin<Box<dyn Future<Output = Result<Response<BoxBody>, std::io::Error>> + Send>> {
    if matches!(ctx.ingress_mode, IngressMode::EncryptedRemote { .. })
        || req.method() != Method::POST
        || is_websocket_upgrade(req.headers())
        || has_unsupported_transfer_encoding(req.headers())
    {
        return Box::pin(handle_http_request(req, req_id, ctx));
    }
    let (parts, body) = req.into_parts();
    if !has_valid_host_headers(&parts, false) {
        return Box::pin(handle_http_request(
            Request::from_parts(parts, body),
            req_id,
            ctx,
        ));
    }
    let raw_host = joined_host_header(&parts.headers);
    let skip_csp = has_upgrade_header(&parts);
    let auth_parts = match authorize_request_with_mode(
        &parts,
        ctx.peer_ip,
        &ctx.state.auth,
        ctx.state.upstream.is_some(),
        &ctx.ingress_mode,
    ) {
        AuthDecision::Allow {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            attach_session,
            actor,
        } => AuthParts {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            proxy_only: false,
            attach_session,
            actor,
        },
        AuthDecision::ProxyOnly {
            strip_query_token,
            resolved_path,
        } => AuthParts {
            set_cookie: None,
            strip_query_token,
            decoded_path: decode_hono_path(&resolved_path),
            resolved_path,
            proxy_only: true,
            attach_session: None,
            actor: "proxy".to_string(),
        },
        AuthDecision::Respond(_) => {
            return Box::pin(handle_http_request(
                Request::from_parts(parts, body),
                req_id,
                ctx,
            ));
        }
    };
    let is_resume_call = auth_parts.decoded_path == "/api/host/resume";
    let is_shutdown_call =
        ctx.state.upstream.is_some() && auth_parts.decoded_path == "/api/shutdown";
    if !(is_resume_call || is_shutdown_call) {
        return Box::pin(handle_http_request(
            Request::from_parts(parts, body),
            req_id,
            ctx,
        ));
    }
    let max_body_bytes =
        resolve_max_body_bytes(&parts.method, &auth_parts, ctx.state.upstream.is_some());
    let cl_over = parse_content_length_header(&parts.headers).is_some_and(|cl| cl > max_body_bytes)
        || body
            .size_hint()
            .exact()
            .is_some_and(|exact| exact > max_body_bytes as u64);
    if cl_over {
        return Box::pin(handle_http_request(
            Request::from_parts(parts, body),
            req_id,
            ctx,
        ));
    }
    let (reply_tx, resp_rx) = oneshot::channel();
    let _ = ctx.lifecycle_tx.send(LifecycleCall {
        parts,
        body,
        peer_ip: ctx.peer_ip,
        req_id,
        chunk_watch: ctx.chunk_watch.clone(),
        max_body_bytes,
        decoded_path: auth_parts.decoded_path,
        set_cookie: auth_parts.set_cookie,
        strip_query_token: auth_parts.strip_query_token,
        proxy_only: auth_parts.proxy_only,
        csp_host: raw_host,
        skip_csp,
        ingress_mode: ctx.ingress_mode,
        tailscale_authenticated: false,
        attach_session: auth_parts.attach_session,
        actor: auth_parts.actor,
        is_resume_call,
        is_shutdown_call,
        reply_tx,
    });
    Box::pin(async move {
        resp_rx
            .await
            .unwrap_or_else(|_| Ok(empty_status_response(StatusCode::INTERNAL_SERVER_ERROR)))
    })
}

fn current_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn bearer_token(parts: &http::request::Parts) -> Option<&str> {
    parts
        .headers
        .get(AUTHORIZATION)
        .and_then(|val| val.to_str().ok())
        .and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.len() >= 7 && trimmed.as_bytes()[..7].eq_ignore_ascii_case(b"bearer ") {
                Some(trimmed[7..].trim())
            } else {
                None
            }
        })
        .filter(|s| !s.is_empty())
}

async fn block_project_removal_if_held(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let (target, is_af_remove) = if *method == Method::DELETE {
        (
            path.strip_prefix("/api/projects/")
                .filter(|id| !id.is_empty() && !id.contains('/'))
                .map(ToString::to_string)?,
            false,
        )
    } else if *method == Method::POST && path == "/api/af/project-remove" {
        let body = ctx.parse_json_or_empty().ok()?;
        (
            body.get("id")
                .or_else(|| body.get("project"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)?,
            true,
        )
    } else {
        return None;
    };
    let scope = match crate::mobile_project_guard::ingress_session_scope(
        ctx.ingress_mode,
        ctx.actor,
        ctx.bearer_token,
        |tok| ctx.b2.verify_cds_token(tok),
    ) {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    let target_for_err = target.clone();
    let check = crate::routes_batch1::run_db(ctx.db, move |db| {
        let Some(project_id) =
            crate::features::read_api::registry::Registry::removal_id(db, target)?
        else {
            return Ok(());
        };
        let allowed = scope.project_filter(db)?(&project_id);
        if !allowed {
            return Err(if is_af_remove {
                af_desk_db::DbError::Forbidden {
                    code: "project_forbidden",
                    message: "This session is not permitted to access this project.".to_string(),
                }
            } else {
                af_desk_db::DbError::NotFound {
                    code: "project_not_found",
                    message: format!("No such project {target_for_err}"),
                }
            });
        }
        db.ensure_project_archivable_no_held(&project_id)
    })
    .await;
    match check {
        Ok(()) => None,
        Err(err) => Some(crate::routes_batch1::db_error_response(
            err,
            &ctx.as_batch1(),
        )),
    }
}

pub async fn dispatch_encrypted_remote_http_request(
    state: Arc<ServerState>,
    session: crate::encrypted_remote_ingress::VerifiedRemoteSession,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response<BoxBody>, std::io::Error> {
    let mut req = Request::new(());
    *req.method_mut() = method;
    *req.uri_mut() = uri;
    *req.headers_mut() = headers;
    let (parts, _) = req.into_parts();
    let is_head = parts.method == Method::HEAD;
    let skip_csp = has_upgrade_header(&parts);

    if has_unsupported_transfer_encoding(&parts.headers) {
        let resp = json_error_opts(
            StatusCode::NOT_IMPLEMENTED,
            "not_implemented",
            "Unsupported Transfer-Encoding",
            None,
            skip_csp,
        );
        return Ok(finalize_local_response(resp, is_head));
    }

    if let Err(err) = crate::encrypted_remote_ingress::check_host_mode_for_tunnel_request(
        state.host_state.current_mode(),
        &parts.method,
    ) {
        return Ok(finalize_local_response(
            err.into_response(skip_csp),
            is_head,
        ));
    }

    let ingress_mode = IngressMode::EncryptedRemote { session };
    let encrypted_remote_check =
        |session: &crate::encrypted_remote_ingress::VerifiedRemoteSession,
         method: &Method|
         -> Result<(), crate::encrypted_remote_ingress::RemoteIngressError> {
            let hub = state
                .encrypted_remote_hub
                .lock()
                .map_err(|_| crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed)?;
            hub.verify_live_http_session(session, method, current_unix_ms())
        };
    let verifiers = AuthVerifiers {
        encrypted_remote_check: Some(&encrypted_remote_check),
        ..AuthVerifiers::default()
    };
    let auth_parts = match authorize_request_with_verifiers_and_mode(
        &parts,
        None,
        &state.auth,
        state.upstream.is_some(),
        verifiers,
        &ingress_mode,
    ) {
        AuthDecision::Allow {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            attach_session,
            actor,
        } => AuthParts {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            proxy_only: false,
            attach_session,
            actor,
        },
        AuthDecision::ProxyOnly { .. } => {
            let resp = empty_status_response(StatusCode::FORBIDDEN);
            return Ok(if is_head {
                empty_boxed_response(resp)
            } else {
                resp
            });
        }
        AuthDecision::Respond(resp) => {
            return Ok(finalize_local_response(resp, is_head));
        }
    };

    if crate::personal_connections::reject_path(
        &parts.method,
        parts.uri.path(),
        &auth_parts.decoded_path,
    ) {
        return Ok(empty_status_response(StatusCode::NOT_FOUND));
    }

    let max_body_bytes =
        resolve_max_body_bytes(&parts.method, &auth_parts, state.upstream.is_some());
    let is_qa_artifact_put = is_qa_artifact_upload_route(&parts.method, &auth_parts.resolved_path);
    let ignore_get_head_body_limit = matches!(parts.method, Method::GET | Method::HEAD);
    if ignore_get_head_body_limit && !body.is_empty() {
        return Ok(finalize_local_response(
            crate::encrypted_remote_ingress::RemoteIngressError::InvalidFrame(
                "body_not_allowed".to_owned(),
            )
            .into_response(skip_csp),
            is_head,
        ));
    }
    if !ignore_get_head_body_limit && body.len() > max_body_bytes {
        let err_resp = if is_qa_artifact_put {
            qa_artifact_too_large_response(max_body_bytes, None, skip_csp)
        } else {
            payload_too_large_response(max_body_bytes, None, skip_csp)
        };
        return Ok(if is_head {
            empty_boxed_response(err_resp)
        } else {
            err_resp
        });
    }

    if let IngressMode::EncryptedRemote { session } = &ingress_mode
        && let Err(err) = crate::encrypted_remote_ingress::enforce_body_project_scope_for_request(
            session,
            &parts.method,
            &auth_parts.decoded_path,
            &parts.headers,
            &body,
        )
    {
        return Ok(finalize_local_response(
            err.into_response(skip_csp),
            is_head,
        ));
    }

    let args = OwnedDispatchArgs {
        parts,
        body_bytes: body,
        peer_ip: None,
        decoded_path: auth_parts.decoded_path,
        set_cookie: auth_parts.set_cookie,
        strip_query_token: auth_parts.strip_query_token,
        proxy_only: false,
        csp_host: None,
        skip_csp,
        ingress_mode,
        tailscale_authenticated: false,
        attach_session: auth_parts.attach_session,
        actor: auth_parts.actor,
        is_resume_call: false,
        is_shutdown_call: false,
        peer_closed: None,
    };

    dispatch_and_apply_lifecycle(args, &state).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncryptedRemoteWsEvent {
    Text(String),
    Binary(Vec<u8>),
    Closed(Option<u16>),
}

pub struct EncryptedRemoteWsSession {
    stream_id: u32,
    path: String,
    from_seq: Option<u64>,
    subscription: crate::auth::SessionSubscription,
    ws: tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>,
    task: Option<tokio::task::JoinHandle<()>>,
    close_code: Option<u16>,
    closed: bool,
}

impl EncryptedRemoteWsSession {
    pub const fn stream_id(&self) -> u32 {
        self.stream_id
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub const fn from_seq(&self) -> Option<u64> {
        self.from_seq
    }

    pub const fn close_code(&self) -> Option<u16> {
        self.close_code
    }

    pub fn is_active(&self) -> bool {
        self.subscription.is_active()
    }

    pub async fn wait_cancelled(&mut self) {
        if self.subscription.is_active() {
            let _ = self.subscription.wait_revoked().await;
        }
    }

    pub async fn send_text(
        &mut self,
        text: impl Into<String>,
    ) -> Result<(), crate::encrypted_remote_ingress::RemoteIngressError> {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        if self.closed || !self.subscription.is_active() {
            return Err(crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed);
        }
        self.ws
            .send(Message::Text(text.into().into()))
            .await
            .map_err(|_| crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed)
    }

    pub async fn send_binary(
        &mut self,
        bytes: Vec<u8>,
    ) -> Result<(), crate::encrypted_remote_ingress::RemoteIngressError> {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        if self.closed || !self.subscription.is_active() {
            return Err(crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed);
        }
        self.ws
            .send(Message::Binary(bytes.into()))
            .await
            .map_err(|_| crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed)
    }

    async fn drain_close_event(&mut self) -> Option<EncryptedRemoteWsEvent> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        let code = loop {
            match tokio::time::timeout_at(deadline, self.ws.next()).await {
                Ok(Some(Ok(Message::Close(frame)))) => {
                    break frame.map(|f| u16::from(f.code));
                }
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(_))) | Ok(None) | Err(_) => break None,
            }
        };
        self.close_code = code;
        self.closed = true;
        Some(EncryptedRemoteWsEvent::Closed(code))
    }

    pub async fn next_event(&mut self) -> Option<EncryptedRemoteWsEvent> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;

        if self.closed {
            return None;
        }
        if !self.subscription.is_active() {
            return self.drain_close_event().await;
        }
        loop {
            let sub = &mut self.subscription;
            let ws = &mut self.ws;
            let outcome = tokio::select! {
                biased;
                () = async {
                    if sub.is_active() {
                        let _ = sub.wait_revoked().await;
                    }
                } => None,
                incoming = ws.next() => Some(incoming),
            };
            match outcome {
                None => return self.drain_close_event().await,
                Some(Some(Ok(Message::Text(text)))) => {
                    return Some(EncryptedRemoteWsEvent::Text(text.to_string()));
                }
                Some(Some(Ok(Message::Binary(bin)))) => {
                    return Some(EncryptedRemoteWsEvent::Binary(bin.to_vec()));
                }
                Some(Some(Ok(Message::Close(frame)))) => {
                    let code = frame.map(|f| u16::from(f.code));
                    self.close_code = code;
                    self.closed = true;
                    return Some(EncryptedRemoteWsEvent::Closed(code));
                }
                Some(Some(Err(_))) | Some(None) => {
                    self.closed = true;
                    return Some(EncryptedRemoteWsEvent::Closed(self.close_code));
                }
                Some(Some(Ok(_))) => continue,
            }
        }
    }

    pub async fn recv_text(&mut self) -> Option<String> {
        loop {
            match self.next_event().await? {
                EncryptedRemoteWsEvent::Text(text) => return Some(text),
                EncryptedRemoteWsEvent::Binary(_) => continue,
                EncryptedRemoteWsEvent::Closed(_) => return None,
            }
        }
    }

    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for EncryptedRemoteWsSession {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

struct WsOpenRollbackGuard<'a> {
    state: &'a ServerState,
    session: &'a crate::encrypted_remote_ingress::VerifiedRemoteSession,
    stream_id: u32,
    armed: bool,
}

impl Drop for WsOpenRollbackGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(mut hub) = self.state.encrypted_remote_hub.lock() {
            hub.rollback_open_ws_stream(self.session, self.stream_id);
        }
    }
}

pub async fn dispatch_encrypted_remote_ws_open(
    state: Arc<ServerState>,
    session: crate::encrypted_remote_ingress::VerifiedRemoteSession,
    frame: crate::encrypted_remote_ingress::ValidatedTunnelFrame,
) -> Result<EncryptedRemoteWsSession, crate::encrypted_remote_ingress::RemoteIngressError> {
    use crate::encrypted_remote_ingress::{
        ChannelKind, RemoteIngressError, ValidatedTunnelFrame, check_host_mode_for_tunnel_session,
        check_remote_route_policy, enforce_project_scope, reject_forbidden_remote_headers,
    };
    use futures_util::StreamExt;
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};

    let ValidatedTunnelFrame::WsOpen {
        stream_id,
        path,
        query,
        sanitized_headers,
        from_seq,
    } = frame
    else {
        return Err(RemoteIngressError::InvalidFrame(
            "expected_ws_open".to_owned(),
        ));
    };

    let mut rollback_guard = WsOpenRollbackGuard {
        state: &state,
        session: &session,
        stream_id,
        armed: true,
    };

    check_host_mode_for_tunnel_session(state.host_state.current_mode())?;
    reject_forbidden_remote_headers(&sanitized_headers)?;
    let normalized_path = path.trim_end_matches('/');
    let normalized_path = if normalized_path.is_empty() {
        "/"
    } else {
        normalized_path
    };
    check_remote_route_policy(&Method::GET, normalized_path, session.permission_scope())?;
    enforce_project_scope(&session, normalized_path, query.as_deref())?;
    if normalized_path != "/ws" {
        return Err(RemoteIngressError::ForbiddenRoute(
            "ws_path_not_supported_over_tunnel",
        ));
    }

    let now_ms = current_unix_ms();
    let subscription = {
        let mut hub = state
            .encrypted_remote_hub
            .lock()
            .map_err(|_| RemoteIngressError::SessionClosed)?;
        if !hub.is_enabled() {
            return Err(RemoteIngressError::Disabled);
        }
        hub.verify_session_trust(&session, now_ms)?;
        hub.check_write_generation(&session)?;
        hub.register_session_subscription(
            &session,
            ChannelKind::WebSocket,
            format!("ws-{}-{stream_id}", session.connection_id()),
            now_ms,
        )?
    };
    if !subscription.is_active() {
        return Err(RemoteIngressError::SessionClosed);
    }

    let Some(db) = state.db.as_ref().map(Arc::clone) else {
        return Err(RemoteIngressError::Disabled);
    };
    if capability::gate(
        &Method::GET,
        normalized_path,
        &capability_probe(&state),
        None,
        false,
    )
    .is_some()
    {
        return Err(RemoteIngressError::ForbiddenRoute("capability_unavailable"));
    }

    let project_scope = session.recall_project_scope();
    let mobile_readonly = session.role() == af_protocol::RemoteRole::MobileReadonly;
    let viewer = crate::mobile_project_scope::WsEventViewer {
        owner: false,
        mobile_readonly,
    };
    let realtime = Arc::clone(&state.batch4_state);
    let data_dir = state.data_dir.clone();
    let server_version = state.config.version.clone();
    let initial_from_seq = from_seq.map(|seq| i64::try_from(seq).unwrap_or(i64::MAX));
    let mut task_sub = subscription.clone();
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let client_ws = WebSocketStream::from_raw_socket(client_io, Role::Client, None).await;
    let task = tokio::spawn(async move {
        let mut server_ws = WebSocketStream::from_raw_socket(server_io, Role::Server, None).await;
        let revoked = {
            let serve = crate::routes_batch4::ws_hub::serve_main_ws_io(
                &mut server_ws,
                db,
                realtime,
                server_version,
                crate::routes_batch4::ws_hub::SocketContext {
                    data_dir,
                    personal: None,
                    subagent_control: None,
                    project_scope,
                    viewer,
                },
                initial_from_seq,
            );
            let cancelled = async {
                if task_sub.is_active() {
                    let _ = task_sub.wait_revoked().await;
                }
            };
            tokio::select! {
                biased;
                () = cancelled => true,
                () = serve => false,
            }
        };
        if revoked {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), async {
                let _ = server_ws
                    .close(Some(CloseFrame {
                        code: CloseCode::Library(4001),
                        reason: "session_revoked".into(),
                    }))
                    .await;
                while let Some(Ok(msg)) = server_ws.next().await {
                    if matches!(msg, Message::Close(_)) {
                        break;
                    }
                }
            })
            .await;
        }
    });

    rollback_guard.armed = false;
    Ok(EncryptedRemoteWsSession {
        stream_id,
        path: normalized_path.to_owned(),
        from_seq,
        subscription,
        ws: client_ws,
        task: Some(task),
        close_code: None,
        closed: false,
    })
}

async fn handle_http_request(
    mut req: Request<Incoming>,
    req_id: u64,
    ctx: ConnCtx,
) -> Result<Response<BoxBody>, std::io::Error> {
    let state = ctx.state;
    let peer_ip = ctx.peer_ip;
    let is_ws_upgrade = is_websocket_upgrade(req.headers());
    let on_upgrade = is_ws_upgrade.then(|| hyper::upgrade::on(&mut req));
    let (mut parts, body) = req.into_parts();

    let is_encrypted_remote = matches!(ctx.ingress_mode, IngressMode::EncryptedRemote { .. });
    if !is_encrypted_remote && !has_valid_host_headers(&parts, is_ws_upgrade) {
        return Ok(with_close_header(empty_status_response(
            StatusCode::BAD_REQUEST,
        )));
    }

    let raw_host = if is_encrypted_remote {
        None
    } else if is_ws_upgrade {
        first_host_header(&parts.headers)
    } else {
        joined_host_header(&parts.headers)
    };
    let csp_host = raw_host.as_deref();
    let is_head = parts.method == Method::HEAD;
    let skip_csp = has_upgrade_header(&parts);

    if has_unsupported_transfer_encoding(&parts.headers) {
        drain_early_body(&parts.headers, body).await;
        ctx.chunk_watch.prune_before(req_id + 1);
        let resp = json_error_opts(
            StatusCode::NOT_IMPLEMENTED,
            "not_implemented",
            "Unsupported Transfer-Encoding",
            csp_host,
            skip_csp,
        );
        return Ok(with_close_header(finalize_local_response(resp, is_head)));
    }

    let ingress_mode = ctx.ingress_mode;
    let ticket_subscription = std::sync::OnceLock::new();
    let live_surface_ticket = std::sync::OnceLock::new();
    let live_surface_ticket_check = |ticket: &str,
                                     surface_id: &str,
                                     request_host: Option<&str>,
                                     request_origin: Option<&str>|
     -> Option<String> {
        let expected_binding = match &ingress_mode {
            IngressMode::Local => crate::live_surface_sessions::TicketBinding::Local,
            IngressMode::TailscaleServe { host } => {
                crate::live_surface_sessions::TicketBinding::TailscaleServe {
                    bound_host: host.clone(),
                }
            }
            IngressMode::SshAttach { .. } => {
                crate::live_surface_sessions::TicketBinding::SshAttach {
                    bound_origin: request_origin?.to_owned(),
                }
            }
            IngressMode::EncryptedRemote { .. } => {
                return None;
            }
        };
        let verified = state.batch3_state.live_surfaces.take_ticket_for_ingress(
            ticket,
            surface_id,
            &expected_binding,
            request_host,
            |candidate| {
                if candidate.actor.starts_with("mobile:") {
                    let Some(mobile_sid) = candidate.mobile_session_id.as_deref() else {
                        return false;
                    };
                    if state
                        .batch2_state
                        .verified_mobile_session_by_id(mobile_sid)
                        .is_none()
                    {
                        return false;
                    }
                }
                if let Some(attach_sid) = candidate.actor.strip_prefix("ssh_attach:")
                    && state
                        .ssh_attach
                        .session_subscription(attach_sid)
                        .is_none_or(|sub| !sub.is_active())
                {
                    return false;
                }
                true
            },
        )?;
        let actor = verified.actor.clone();
        live_surface_ticket.set(verified).ok()?;
        Some(actor)
    };
    let ticket_check = |ticket: &str| match &ingress_mode {
        IngressMode::TailscaleServe { host } => state
            .batch2_state
            .take_mobile_ws_ticket_for_host(ticket, host)
            .is_some_and(|subscription| ticket_subscription.set(subscription).is_ok()),
        IngressMode::Local => {
            state.batch2_state.take_ws_ticket(ticket)
                || raw_host
                    .as_deref()
                    .and_then(|host| {
                        state
                            .batch2_state
                            .take_mobile_ws_ticket_for_host(ticket, host)
                    })
                    .is_some_and(|subscription| ticket_subscription.set(subscription).is_ok())
        }
        IngressMode::SshAttach { .. } | IngressMode::EncryptedRemote { .. } => false,
    };
    let cds_check = |token: &str, host: &str| -> Option<String> {
        state.batch2_state.verify_cds_token_for_host(token, host)
    };
    let mobile_account_mgmt_check = || -> bool {
        state
            .data_dir
            .as_deref()
            .is_some_and(af_desk_db::read_mobile_allow_account_management_from_dir)
    };
    let attach_check = |token: &str| state.ssh_attach.verify_cookie_token(token);
    let encrypted_remote_check =
        |session: &crate::encrypted_remote_ingress::VerifiedRemoteSession,
         method: &Method|
         -> Result<(), crate::encrypted_remote_ingress::RemoteIngressError> {
            let hub = state
                .encrypted_remote_hub
                .lock()
                .map_err(|_| crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed)?;
            hub.verify_live_http_session(session, method, current_unix_ms())
        };
    let verifiers = if state.upstream.is_none() && state.db.is_some() {
        AuthVerifiers {
            ws_ticket: Some(&ticket_check),
            live_surface_ticket: Some(&live_surface_ticket_check),
            cds_bearer: Some(&cds_check),
            attach_cookie: Some(&attach_check),
            mobile_account_management: Some(&mobile_account_mgmt_check),
            encrypted_remote_check: Some(&encrypted_remote_check),
        }
    } else if state.upstream.is_none() {
        AuthVerifiers {
            ws_ticket: None,
            live_surface_ticket: None,
            cds_bearer: None,
            attach_cookie: Some(&attach_check),
            mobile_account_management: None,
            encrypted_remote_check: Some(&encrypted_remote_check),
        }
    } else {
        AuthVerifiers {
            encrypted_remote_check: Some(&encrypted_remote_check),
            ..AuthVerifiers::default()
        }
    };
    let tailscale_authenticated = match &ingress_mode {
        IngressMode::TailscaleServe { host } if state.upstream.is_none() && state.db.is_some() => {
            has_valid_cds_bearer_for_host(&parts, host, &cds_check)
        }
        _ => false,
    };
    if matches!(ingress_mode, IngressMode::EncryptedRemote { .. })
        && let Err(err) = crate::encrypted_remote_ingress::check_host_mode_for_tunnel_request(
            state.host_state.current_mode(),
            &parts.method,
        )
    {
        drain_early_body(&parts.headers, body).await;
        ctx.chunk_watch.prune_before(req_id + 1);
        let resp = err.into_response(skip_csp);
        return Ok(if is_ws_upgrade {
            ws_capability_rejected_response(boxed_response(resp), is_head)
        } else {
            finalize_local_response(resp, is_head)
        });
    }
    let auth_parts = match authorize_request_with_verifiers_and_mode(
        &parts,
        if matches!(ingress_mode, IngressMode::EncryptedRemote { .. }) {
            None
        } else {
            Some(peer_ip)
        },
        &state.auth,
        state.upstream.is_some(),
        verifiers,
        &ingress_mode,
    ) {
        AuthDecision::Allow {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            attach_session,
            actor,
        } => AuthParts {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            proxy_only: false,
            attach_session,
            actor,
        },
        AuthDecision::ProxyOnly {
            strip_query_token,
            resolved_path,
        } => AuthParts {
            set_cookie: None,
            strip_query_token,
            decoded_path: decode_hono_path(&resolved_path),
            resolved_path,
            proxy_only: true,
            attach_session: None,
            actor: "proxy".to_string(),
        },
        AuthDecision::Respond(resp) => {
            let resolved_path = resolve_pathname(parts.uri.path());
            let decoded_path = decode_hono_path(&resolved_path);
            if matches!(ingress_mode, IngressMode::Local)
                && resp.status() == StatusCode::UNAUTHORIZED
                && !is_ws_upgrade
                && matches!(parts.method, Method::GET | Method::HEAD)
                && decoded_path == "/readyz"
            {
                AuthParts {
                    set_cookie: None,
                    strip_query_token: false,
                    resolved_path,
                    decoded_path,
                    proxy_only: false,
                    attach_session: None,
                    actor: "anonymous".to_string(),
                }
            } else {
                drain_early_body(&parts.headers, body).await;
                ctx.chunk_watch.prune_before(req_id + 1);
                if is_ws_upgrade {
                    if resp.status() == StatusCode::FORBIDDEN
                        || (resp.status() == StatusCode::UNAUTHORIZED
                            && decoded_path == af_protocol::live_surface::LIVE_SURFACE_WS_PATH)
                    {
                        return Ok(ws_capability_rejected_response(
                            boxed_response(resp),
                            is_head,
                        ));
                    }
                    return Ok(ws_rejected_response(boxed_response(resp), is_head));
                }
                if resp
                    .extensions()
                    .get::<crate::auth::ReadonlyMobileDenial>()
                    .is_some()
                    && let Some(db) = state.db.as_ref()
                    && let Some(parent) =
                        crate::routes_batch3::subagent_stop::parent_id(&parts.method, &decoded_path)
                {
                    let scope = crate::mobile_project_guard::ingress_session_scope(
                        &ingress_mode,
                        crate::routes_batch2::SCOPE_MOBILE_READONLY,
                        bearer_token(&parts),
                        |token| state.batch2_state.verify_cds_token(token),
                    );
                    let denial = crate::routes_batch3::subagent_stop::reject(
                        db, parent, scope, None, csp_host, skip_csp,
                    )
                    .await;
                    return Ok(finalize_local_response(denial, is_head));
                }
                if resp.status() == StatusCode::UNAUTHORIZED
                    && let (Some(open_db), Some(dir)) = (state.db.as_ref(), state.data_dir.as_ref())
                    && let Err(err) =
                        crate::routes_batch2::network_mobile_config::flush_expired_mobile_devices_detailed(
                            open_db,
                            &state.batch2_state,
                            dir,
                            state.auth.port,
                            Some(&state.batch4_state),
                            true,
                        )
                        .await
                {
                    match err {
                        crate::routes_batch2::network_mobile_config::FlushExpiredError::Persist(
                            msg,
                        ) => {
                            eprintln!("Expired mobile device cleanup deferred on 401: {msg}");
                        }
                        crate::routes_batch2::network_mobile_config::FlushExpiredError::Hold(
                            msg,
                        ) => {
                            eprintln!("Expired mobile device hold failed on 401: {msg}");
                            return Ok(finalize_local_response(
                                crate::routes_wave0::json_error_opts(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "internal_error",
                                    "멈춘 말 상태를 저장하지 못했어요.",
                                    csp_host,
                                    skip_csp,
                                ),
                                is_head,
                            ));
                        }
                    }
                }
                return Ok(finalize_local_response(resp, is_head));
            }
        }
    };

    if crate::personal_connections::reject_path(
        &parts.method,
        parts.uri.path(),
        &auth_parts.decoded_path,
    ) {
        return Ok(empty_status_response(StatusCode::NOT_FOUND));
    }

    if !auth_parts.proxy_only
        && let Some(db) = state.db.as_ref()
        && let Some(relative) = auth_parts.decoded_path.strip_prefix("/api")
        && crate::routes_personal_assist::is_personal_assist_path(relative)
    {
        let req = crate::routes_personal_assist::PersonalAssistRequest {
            db,
            actor: &auth_parts.actor,
            raw_query: parts.uri.query(),
            body: &[],
            csp_host,
            skip_csp,
        };
        let response = crate::routes_personal_assist::before_body(
            &parts.method,
            relative,
            &req,
            state.personal_reply_style_state(),
        )
        .or_else(|| {
            let grant = crate::personal_access::capture(
                db,
                &state.batch2_state,
                &ingress_mode,
                &auth_parts.actor,
                bearer_token(&parts),
            );
            crate::personal_access::admit(
                grant,
                &mut parts,
                relative,
                !body.is_end_stream(),
                csp_host,
                skip_csp,
            )
        });
        if let Some(mut response) = response {
            response.headers_mut().insert(
                http::header::CACHE_CONTROL,
                http::HeaderValue::from_static("no-store"),
            );
            ctx.chunk_watch.prune_before(req_id + 1);
            return Ok(with_close_header(finalize_local_response(
                attach_cookie(response, auth_parts.set_cookie),
                is_head,
            )));
        }
    }

    let max_body_bytes =
        resolve_max_body_bytes(&parts.method, &auth_parts, state.upstream.is_some());

    let is_qa_artifact_put = !auth_parts.proxy_only
        && is_qa_artifact_upload_route(&parts.method, &auth_parts.resolved_path);

    let ignore_get_head_body_limit = matches!(parts.method, Method::GET | Method::HEAD)
        && !is_ws_upgrade
        && auth_parts.decoded_path != crate::personal_connections::MANAGEMENT
        && auth_parts.decoded_path != crate::personal_connections::device::PENDING
        && auth_parts.decoded_path != crate::personal_host::STATUS
        && crate::personal_connections::handoff_session_id(&parts.method, &auth_parts.decoded_path)
            .is_none();
    if !ignore_get_head_body_limit {
        let cl_over = parse_content_length_header(&parts.headers)
            .is_some_and(|cl| cl > max_body_bytes)
            || body
                .size_hint()
                .exact()
                .is_some_and(|exact| exact > max_body_bytes as u64);
        if cl_over {
            drain_early_body(&parts.headers, body).await;
            ctx.chunk_watch.prune_before(req_id + 1);
            let err_resp = if is_qa_artifact_put {
                qa_artifact_too_large_response(max_body_bytes, csp_host, skip_csp)
            } else {
                payload_too_large_response(max_body_bytes, csp_host, skip_csp)
            };
            if is_ws_upgrade {
                return Ok(ws_rejected_response(err_resp, is_head));
            }
            return Ok(if is_head {
                empty_boxed_response(err_resp)
            } else {
                err_resp
            });
        }
    }

    if !is_ws_upgrade
        && !is_bot_workflow_run_path(&parts.method, &auth_parts.decoded_path)
        && is_boot_hold_blocked(
            &state,
            &parts.method,
            &auth_parts.decoded_path,
            &[],
            auth_parts.proxy_only,
        )
        && !crate::mobile_project_guard::is_project_scoped(
            &parts,
            &ingress_mode,
            &auth_parts.actor,
            state.batch2_state.as_ref(),
        )
        && (parts.headers.contains_key(CONTENT_LENGTH) || body.is_end_stream())
    {
        let (drained_body, finished) =
            drain_early_body_bytes(&parts.headers, body, max_body_bytes).await;
        ctx.chunk_watch.prune_before(req_id + 1);
        if let Some(logger) = &state.shadow_logger {
            logger
                .log_request(
                    parts.method.as_str(),
                    &parts.uri,
                    &parts.headers,
                    &drained_body,
                )
                .await;
        }
        let resp = boxed_response(attach_cookie(
            boot_hold_response(csp_host, skip_csp),
            auth_parts.set_cookie,
        ));
        let final_resp = if is_head {
            empty_boxed_response(resp)
        } else {
            resp
        };
        return Ok(if finished {
            final_resp
        } else {
            with_close_header(final_resp)
        });
    }

    let is_resume_call = !is_ws_upgrade
        && parts.method == Method::POST
        && auth_parts.decoded_path == "/api/host/resume";
    let is_shutdown_call = !is_ws_upgrade
        && (state.upstream.is_some() || state.db.is_some())
        && parts.method == Method::POST
        && auth_parts.decoded_path == "/api/shutdown";
    let cancel_on_disconnect = !(is_resume_call || is_shutdown_call);

    if is_resume_call || is_shutdown_call {
        let (reply_tx, resp_rx) = oneshot::channel();
        if ctx
            .lifecycle_tx
            .send(LifecycleCall {
                parts,
                body,
                peer_ip,
                req_id,
                chunk_watch: ctx.chunk_watch.clone(),
                max_body_bytes,
                decoded_path: auth_parts.decoded_path,
                set_cookie: auth_parts.set_cookie,
                strip_query_token: auth_parts.strip_query_token,
                proxy_only: auth_parts.proxy_only,
                csp_host: raw_host,
                skip_csp,
                ingress_mode,
                tailscale_authenticated,
                attach_session: auth_parts.attach_session,
                actor: auth_parts.actor,
                is_resume_call,
                is_shutdown_call,
                reply_tx,
            })
            .is_err()
        {
            return Ok(empty_status_response(StatusCode::INTERNAL_SERVER_ERROR));
        }
        return resp_rx
            .await
            .unwrap_or_else(|_| Ok(empty_status_response(StatusCode::INTERNAL_SERVER_ERROR)));
    }

    let body_bytes = if is_ws_upgrade {
        match read_bounded_body(
            &parts.headers,
            body,
            max_body_bytes,
            csp_host,
            skip_csp,
            Some((req_id, &ctx.chunk_watch)),
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(err_resp) => {
                ctx.chunk_watch.prune_before(req_id + 1);
                return Ok(ws_rejected_response(*err_resp, is_head));
            }
        }
    } else if ignore_get_head_body_limit {
        let skip_body_read = state.upstream.is_none()
            || (!auth_parts.proxy_only
                && is_native_wave0_path(&parts.method, &auth_parts.decoded_path));
        if skip_body_read {
            let should_drain = !body.is_end_stream()
                && (parts.headers.contains_key(TRANSFER_ENCODING)
                    || parse_content_length_header(&parts.headers)
                        .is_some_and(|cl| cl > 0 && cl <= max_body_bytes));
            if should_drain {
                let _ = ctx.body_drain_tx.send((body, max_body_bytes));
            }
            Bytes::new()
        } else if body.is_end_stream() {
            Bytes::new()
        } else if parts.headers.contains_key(TRANSFER_ENCODING)
            || parse_content_length_header(&parts.headers).is_some_and(|cl| cl <= max_body_bytes)
        {
            match read_bounded_body(
                &parts.headers,
                body,
                max_body_bytes,
                csp_host,
                skip_csp,
                Some((req_id, &ctx.chunk_watch)),
            )
            .await
            {
                Ok(bytes) => bytes,
                Err(_) => Bytes::new(),
            }
        } else {
            Bytes::new()
        }
    } else {
        match read_bounded_body(
            &parts.headers,
            body,
            max_body_bytes,
            csp_host,
            skip_csp,
            Some((req_id, &ctx.chunk_watch)),
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(err_resp) => {
                ctx.chunk_watch.prune_before(req_id + 1);
                if is_qa_artifact_put && err_resp.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    return Ok(qa_artifact_too_large_response(
                        max_body_bytes,
                        csp_host,
                        skip_csp,
                    ));
                }
                return Ok(*err_resp);
            }
        }
    };
    ctx.chunk_watch.prune_before(req_id + 1);
    let _ = &ctx.req_seq;

    if is_ws_upgrade {
        ctx.framing_active.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = ctx.chunk_watch.tracker.lock() {
            guard.declared_chunks.clear();
        }
        if !auth_parts.proxy_only
            && let Some(logger) = &state.shadow_logger
        {
            logger
                .log_request(
                    parts.method.as_str(),
                    &parts.uri,
                    &parts.headers,
                    &body_bytes,
                )
                .await;
        }
        if let Some(upstream) = &state.upstream {
            let (resp, tunnel) = forward_websocket_upgrade(
                upstream,
                &parts,
                body_bytes,
                on_upgrade,
                WsUpgradeOpts {
                    rust_port: state.auth.port,
                    csp_host,
                    strip_token: auth_parts.strip_query_token,
                    rust_set_cookie: auth_parts.set_cookie.as_deref(),
                    pre_response_1xx: Some(ctx.pre_response_1xx),
                },
            )
            .await;
            if let Some(ws_tunnel) = tunnel {
                let _ = ctx.ws_tunnel_tx.send(ws_tunnel);
            }
            return Ok(resp);
        }
        let live_surface_verified = live_surface_ticket.into_inner();
        let mobile_ticket = ticket_subscription.get().map(|(id, _)| id.clone());
        let mobile_bearer =
            live_surface_verified.is_none() && auth_parts.actor.starts_with("mobile:");
        let ws_subscription = if let IngressMode::EncryptedRemote { session } = &ingress_mode {
            let Some(subscription) = state
                .encrypted_remote_hub
                .lock()
                .ok()
                .and_then(|mut hub| {
                    hub.register_session_subscription(
                        session,
                        crate::encrypted_remote_ingress::ChannelKind::WebSocket,
                        format!("ws-{}", session.connection_id()),
                        current_unix_ms(),
                    )
                    .ok()
                })
                .filter(crate::auth::SessionSubscription::is_active)
            else {
                return Ok(ws_rejected_response(
                    empty_status_response(StatusCode::UNAUTHORIZED),
                    is_head,
                ));
            };
            Some(subscription)
        } else if let Some(ref ls_ticket) = live_surface_verified {
            if let Some(mobile_sid) = ls_ticket.mobile_session_id.as_deref() {
                let Some(session) = state
                    .batch2_state
                    .mobile_subscription_by_id(mobile_sid)
                    .filter(crate::auth::SessionSubscription::is_active)
                else {
                    return Ok(ws_rejected_response(
                        empty_status_response(StatusCode::UNAUTHORIZED),
                        is_head,
                    ));
                };
                Some(session)
            } else if let Some(attach_sid) = ls_ticket.actor.strip_prefix("ssh_attach:") {
                let Some(session) = state
                    .ssh_attach
                    .session_subscription(attach_sid)
                    .filter(crate::auth::SessionSubscription::is_active)
                else {
                    return Ok(ws_rejected_response(
                        empty_status_response(StatusCode::UNAUTHORIZED),
                        is_head,
                    ));
                };
                Some(session)
            } else {
                None
            }
        } else if mobile_bearer {
            let Some(session) = bearer_token(&parts)
                .and_then(|token| state.batch2_state.mobile_subscription(token))
                .filter(crate::auth::SessionSubscription::is_active)
            else {
                return Ok(ws_rejected_response(
                    empty_status_response(StatusCode::UNAUTHORIZED),
                    is_head,
                ));
            };
            Some(session)
        } else if let Some(attach_sess) = auth_parts.attach_session.as_ref() {
            let Some(session) = state
                .ssh_attach
                .session_subscription(&attach_sess.session_id)
                .filter(crate::auth::SessionSubscription::is_active)
            else {
                let resp = boxed_response(json_error_opts(
                    StatusCode::UNAUTHORIZED,
                    "sign_in_required",
                    "Desktop attach session required",
                    csp_host,
                    skip_csp,
                ));
                return Ok(ws_rejected_response(resp, is_head));
            };
            Some(session)
        } else {
            match ticket_subscription.into_inner() {
                Some((_, session)) if session.is_active() => Some(session),
                Some(_) => {
                    return Ok(ws_rejected_response(
                        empty_status_response(StatusCode::UNAUTHORIZED),
                        is_head,
                    ));
                }
                None => None,
            }
        };
        let (ws_project_scope, ws_mobile_readonly) =
            if let IngressMode::EncryptedRemote { session } = &ingress_mode {
                (
                    session.recall_project_scope(),
                    session.role() == af_protocol::RemoteRole::MobileReadonly,
                )
            } else if let Some(ref ls_ticket) = live_surface_verified {
                if let Some(mobile_sid) = ls_ticket.mobile_session_id.as_deref() {
                    let Some(verified) =
                        state.batch2_state.verified_mobile_session_by_id(mobile_sid)
                    else {
                        return Ok(ws_rejected_response(
                            empty_status_response(StatusCode::UNAUTHORIZED),
                            is_head,
                        ));
                    };
                    let readonly = verified.scope == crate::http_primitives::SCOPE_MOBILE_READONLY;
                    (verified.project_scope(), readonly)
                } else {
                    (
                        crate::approved_recall::RecallProjectScope::Unrestricted,
                        false,
                    )
                }
            } else if let Some(session_id) = mobile_ticket.as_deref() {
                let Some(verified) = state.batch2_state.verified_mobile_session_by_id(session_id)
                else {
                    return Ok(ws_rejected_response(
                        empty_status_response(StatusCode::UNAUTHORIZED),
                        is_head,
                    ));
                };
                let readonly = verified.scope == crate::http_primitives::SCOPE_MOBILE_READONLY;
                (verified.project_scope(), readonly)
            } else {
                match crate::mobile_project_guard::mobile_session_scope(
                    &auth_parts.actor,
                    bearer_token(&parts),
                    |token| state.batch2_state.verify_cds_token(token),
                ) {
                    Ok(scope) => (
                        scope,
                        auth_parts.actor == crate::http_primitives::SCOPE_MOBILE_READONLY,
                    ),
                    Err(_) => {
                        return Ok(ws_rejected_response(
                            empty_status_response(StatusCode::UNAUTHORIZED),
                            is_head,
                        ));
                    }
                }
            };
        let ws_owner = crate::oncall_repro::is_owner_approval_actor(&auth_parts.actor)
            || (matches!(ingress_mode, IngressMode::Local)
                && auth_parts.actor == "ws_ticket:authenticated"
                && mobile_ticket.is_none()
                && live_surface_verified.is_none());
        if !auth_parts.proxy_only
            && state.db.is_some()
            && let Some(resp) = capability::gate(
                &parts.method,
                &auth_parts.decoded_path,
                &capability_probe(&state),
                csp_host,
                skip_csp,
            )
        {
            let resp = boxed_response(attach_cookie(resp, auth_parts.set_cookie));
            return Ok(ws_capability_rejected_response(resp, is_head));
        }
        let is_live_surface = live_surface_verified.is_some();
        let live_surface_subscription = is_live_surface.then(|| ws_subscription.clone()).flatten();
        if let Some(db) = state.db.as_ref()
            && let Some((resp, fut_opt)) = try_handle_batch4_ws(Batch4WsParams {
                session: (!is_live_surface).then_some(ws_subscription).flatten(),
                personal: (auth_parts.decoded_path == "/ws")
                    .then(|| {
                        crate::personal_access::PersonalSocket::register(
                            &state.batch2_state,
                            &ingress_mode,
                            &auth_parts.actor,
                            bearer_token(&parts),
                            mobile_ticket.as_deref(),
                        )
                    })
                    .flatten(),
                project_scope: ws_project_scope,
                subagent_control: (auth_parts.decoded_path == "/ws")
                    .then(|| {
                        build_ws_subagent_control(
                            &state,
                            &ingress_mode,
                            &auth_parts.actor,
                            bearer_token(&parts),
                            mobile_ticket.as_deref(),
                            auth_parts.attach_session.as_ref(),
                        )
                    })
                    .flatten(),
                owner: crate::oncall_repro::is_owner_approval_actor(&auth_parts.actor),
                viewer: crate::mobile_project_scope::WsEventViewer {
                    owner: ws_owner,
                    mobile_readonly: ws_mobile_readonly,
                },
                parts: &parts,
                decoded_path: &auth_parts.decoded_path,
                set_cookie: auth_parts.set_cookie.as_deref(),
                csp_host,
                skip_csp,
                db,
                realtime: &state.batch4_state,
                live_browser: state.live_browser.as_ref(),
                session_locker: {
                    let b3 = Arc::clone(&state.batch3_state);
                    Arc::new(move |sid: &str| b3.session_lock(sid))
                },
                live_surfaces: &state.batch3_state.live_surfaces,
                live_surface_subscription,
                live_surface_allowed_projects: (live_surface_verified.is_some()).then(|| {
                    let b2 = Arc::clone(&state.batch2_state);
                    Arc::new(move |mobile_sid: &str| {
                        b2.verified_mobile_session_by_id(mobile_sid)
                            .map(|verified| verified.project_scope())
                    })
                        as crate::routes_batch4::live_surface_ws::AllowedProjectsResolver
                }),
                live_surface_ticket: live_surface_verified,
                data_dir: state.data_dir.as_deref(),
                server_version: &state.config.version,
                on_upgrade,
            })
        {
            if let Some(fut) = fut_opt {
                let _ = ctx.native_ws_tx.send(fut);
                return Ok(resp);
            }
            return Ok(ws_capability_rejected_response(resp, is_head));
        }
        let resp = boxed_response(attach_cookie(
            not_found_response(csp_host, skip_csp),
            auth_parts.set_cookie,
        ));
        return Ok(ws_rejected_response(resp, is_head));
    }

    if !auth_parts.proxy_only
        && let Some(logger) = &state.shadow_logger
    {
        logger
            .log_request(
                parts.method.as_str(),
                &parts.uri,
                &parts.headers,
                &body_bytes,
            )
            .await;
    }

    let args = OwnedDispatchArgs {
        parts,
        body_bytes,
        peer_ip: if matches!(ingress_mode, IngressMode::EncryptedRemote { .. }) {
            None
        } else {
            Some(peer_ip)
        },
        decoded_path: auth_parts.decoded_path,
        set_cookie: auth_parts.set_cookie,
        strip_query_token: auth_parts.strip_query_token,
        proxy_only: auth_parts.proxy_only,
        csp_host: raw_host,
        skip_csp,
        ingress_mode,
        tailscale_authenticated,
        attach_session: auth_parts.attach_session,
        actor: auth_parts.actor,
        is_resume_call,
        is_shutdown_call,
        peer_closed: cancel_on_disconnect.then_some(ctx.peer_closed),
    };

    dispatch_and_apply_lifecycle(args, &state).await
}

struct OwnedDispatchArgs {
    parts: http::request::Parts,
    body_bytes: Bytes,
    peer_ip: Option<IpAddr>,
    decoded_path: String,
    set_cookie: Option<String>,
    strip_query_token: bool,
    proxy_only: bool,
    csp_host: Option<String>,
    skip_csp: bool,
    ingress_mode: IngressMode,
    tailscale_authenticated: bool,
    attach_session: Option<VerifiedAttachSession>,
    actor: String,
    is_resume_call: bool,
    is_shutdown_call: bool,
    peer_closed: Option<watch::Receiver<bool>>,
}

async fn dispatch_and_apply_lifecycle(
    args: OwnedDispatchArgs,
    state: &Arc<ServerState>,
) -> Result<Response<BoxBody>, std::io::Error> {
    let is_resume_call = args.is_resume_call;
    let is_shutdown_call = args.is_shutdown_call;
    let dispatched = if crate::phone_send::is_send_execute(&args.parts.method, &args.decoded_path) {
        let state = Arc::clone(state);
        tokio::spawn(async move { dispatch_authenticated(args, &state).await })
            .await
            .map_err(std::io::Error::other)??
    } else {
        dispatch_authenticated(args, state).await?
    };
    let resp = crate::auth::enforce_cors_credentials_guard(dispatched);
    let status_is_ok = resp.status() == StatusCode::OK;
    let resume_succeeded = is_resume_call && status_is_ok;
    let shutdown_triggered = resume_succeeded || (is_shutdown_call && status_is_ok);
    if resume_succeeded && state.upstream.is_some() {
        state.host_state.mark_resumed(HostMode::Normal);
    }
    if shutdown_triggered {
        let _ = state.resume_deadline_tx.send_if_modified(|current| {
            if current.is_some() {
                false
            } else {
                *current = Some(tokio::time::Instant::now() + RESUME_SHUTDOWN_DELAY);
                true
            }
        });
        return Ok(with_close_header(resp));
    }
    Ok(resp)
}

fn qa_artifact_too_large_response(
    max_bytes: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<BoxBody> {
    boxed_response(json_error_opts(
        StatusCode::INSUFFICIENT_STORAGE,
        "artifact_too_large",
        &format!("QA artifact exceeds maximum single-file size ({max_bytes} bytes)"),
        csp_host,
        skip_csp,
    ))
}

fn capability_probe(state: &ServerState) -> ProbeCtx<'_> {
    let af_cli_caps = state.af_cli_probe.cached_summary();
    let probe = ProbeCtx::new(Some(&*state.computer_use))
        .with_data_dir(state.data_dir.as_deref())
        .with_qa_browser(
            state
                .qa_browser
                .as_deref()
                .map(|m| m as &(dyn crate::capability::QaBrowserProbe + Sync)),
        )
        .with_live_browser_available(
            state
                .live_browser
                .as_deref()
                .is_some_and(LiveBrowserManager::has_browser_binary),
        )
        .with_live_ios_available(af_desk_routes::qa_tooling::ios_simctl_tooling_present_cached())
        .with_live_android_available(af_desk_routes::qa_tooling::android_adb_tooling_present())
        .with_live_idb_available(af_desk_routes::qa_tooling::ios_live_input_tooling_present())
        .with_lsp_runtime_disabled(
            state.lsp_manager.is_disabled() || state.lsp_manager.is_policy_disabled(),
        )
        .with_db(state.db.as_deref())
        .with_personal_connector_read(
            state
                .db
                .as_deref()
                .zip(state.batch3_state.personal_workflow_server.as_ref()),
        )
        .with_personal_device_query(
            if state.db.as_deref().is_some_and(|db| {
                let live = state.batch2_state.live_standard_mobile_device_ids();
                db.personal_device_query_available_for_devices(&live)
                    .unwrap_or(false)
            }) {
                crate::capability::State::Available
            } else {
                crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
            },
        )
        .with_personal_reply_style(state.personal_reply_style_state())
        .with_cli_auto_update(state.provider_update.cli_auto_update_capability_state())
        .with_af_cli_capabilities(af_cli_caps)
        .with_af_available(crate::capability::af_cli_available(af_cli_caps))
        .with_landlock_abi(crate::capability::cached_linux_landlock_abi())
        .with_completion_checks_state(
            if state.batch3_state.completion_checks.is_capability_enabled() {
                crate::capability::State::Available
            } else {
                crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
            },
        )
        .with_ssh_attach_enabled(state.ssh_attach.is_enabled())
        .with_human_checks_state(
            if state
                .batch3_state
                .human_checks_enabled
                .load(std::sync::atomic::Ordering::Acquire)
            {
                crate::capability::State::Available
            } else {
                crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
            },
        )
        .with_direct_api(state.direct_api.probe_snapshot(
            state.db.as_deref(),
            state.data_dir.as_deref(),
            Some(state.direct_api.keystore()),
        ));
    #[cfg(any(test, feature = "test-support"))]
    let probe = if let Some(handoff_state) = *state
        .batch3_state
        .test_project_improvement_handoff_state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
    {
        probe.with_project_improvement_handoff_state(handoff_state)
    } else {
        probe
    };
    probe
}

fn is_bot_workflow_run_path(method: &Method, decoded_path: &str) -> bool {
    if *method != Method::POST {
        return false;
    }
    let Some(stripped) = decoded_path.strip_prefix("/api/") else {
        return false;
    };
    let segments: Vec<&str> = stripped.trim_end_matches('/').split('/').collect();
    matches!(segments.as_slice(), ["bots", _, "workflows", _, "run"])
}

fn is_bot_workflow_dry_run(method: &Method, decoded_path: &str, body_bytes: &[u8]) -> bool {
    if !is_bot_workflow_run_path(method, decoded_path) {
        return false;
    }
    serde_json::from_slice::<serde_json::Value>(body_bytes)
        .ok()
        .and_then(|v| v.get("dryRun").and_then(serde_json::Value::as_bool))
        == Some(true)
}

fn is_boot_hold_blocked(
    state: &ServerState,
    method: &Method,
    decoded_path: &str,
    body_bytes: &[u8],
    proxy_only: bool,
) -> bool {
    !proxy_only
        && state.host_state.current_mode() == HostMode::BootHold
        && decoded_path.starts_with("/api/")
        && !is_bot_workflow_dry_run(method, decoded_path, body_bytes)
        && is_boot_hold_blocked_start_path(method.as_str(), decoded_path)
}

fn is_native_wave0_path(method: &Method, decoded_path: &str) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
        && matches!(decoded_path, "/api/health" | "/api/host/status" | "/readyz")
}

async fn dispatch_authenticated(
    args: OwnedDispatchArgs,
    state: &Arc<ServerState>,
) -> Result<Response<BoxBody>, std::io::Error> {
    if args.proxy_only {
        return Box::pin(dispatch_in_request_scope(args, state)).await;
    }
    let authorized =
        crate::mobile_project_guard::authorize(crate::mobile_project_guard::GuardedRequest {
            parts: &args.parts,
            path: &args.decoded_path,
            body: &args.body_bytes,
            ingress_mode: &args.ingress_mode,
            actor: &args.actor,
            handler_bearer: bearer_token(&args.parts),
            db: state.db.as_ref(),
            b2: state.batch2_state.as_ref(),
            data_dir: state.data_dir.as_deref(),
            starts_held: is_boot_hold_blocked(
                state,
                &args.parts.method,
                &args.decoded_path,
                &args.body_bytes,
                args.proxy_only,
            ),
            csp_host: args.csp_host.as_deref(),
            skip_csp: args.skip_csp,
        })
        .await;
    match authorized {
        Ok(authorized) => {
            let missing = authorized
                .missing_answer(args.csp_host.as_deref(), args.skip_csp)
                .map(|answer| attach_cookie(answer, args.set_cookie.clone()));
            let is_head = args.parts.method == Method::HEAD;
            let is_mutation = !matches!(
                args.parts.method,
                Method::GET | Method::HEAD | Method::OPTIONS
            );
            let accept_encoding: Vec<HeaderValue> = args
                .parts
                .headers
                .get_all(http::header::ACCEPT_ENCODING)
                .iter()
                .cloned()
                .collect();
            let revalidation = (args.parts.method == Method::GET)
                .then(|| crate::features::read_api::etag::presented(&args.parts.headers));
            let snapshot_ctx = crate::features::read_api::snapshot::SnapshotRevalidateCtx {
                presented: revalidation.clone().unwrap_or_default(),
                cache: Arc::clone(&state.batch4_state.snapshot_etag_cache),
                snapshot_revision: state.batch4_state.snapshot_revision(),
                allow_fast_304: revalidation.is_some() && !authorized.strip_foreign_items,
            };
            let response = crate::mobile_project_guard::with_request_scope(
                authorized.scope.clone(),
                crate::features::read_api::snapshot::with_revalidate_ctx(
                    snapshot_ctx,
                    Box::pin(dispatch_in_request_scope(args, state)),
                ),
            )
            .await?;
            if is_mutation {
                state.batch4_state.bump_snapshot_revision();
            }
            let is_refused =
                response.status().is_client_error() || response.status().is_server_error();
            if let Some(missing) = missing.filter(|_| is_refused) {
                return Ok(finalize_local_response(missing, false));
            }
            let response = if authorized.strip_foreign_items {
                crate::mobile_project_guard::strip_foreign_items(
                    state.db.as_ref(),
                    authorized.scope,
                    response,
                )
                .await?
            } else {
                response
            };
            let response = match revalidation {
                Some(presented) => {
                    crate::features::read_api::etag::revalidate(&presented, response).await?
                }
                None => response,
            };
            crate::features::read_api::http_compress::maybe_gzip_response(
                &accept_encoding,
                response,
                is_head,
            )
            .await
        }
        Err(denial) => Ok(finalize_local_response(
            attach_cookie(*denial, args.set_cookie),
            args.parts.method == Method::HEAD,
        )),
    }
}

async fn dispatch_in_request_scope(
    args: OwnedDispatchArgs,
    state: &Arc<ServerState>,
) -> Result<Response<BoxBody>, std::io::Error> {
    let OwnedDispatchArgs {
        parts,
        body_bytes,
        peer_ip,
        decoded_path,
        set_cookie,
        strip_query_token,
        proxy_only,
        csp_host,
        skip_csp,
        ingress_mode,
        tailscale_authenticated,
        attach_session,
        actor,
        peer_closed,
        ..
    } = args;
    let csp_host_ref = csp_host.as_deref();
    let tailscale_ingress_host = match &ingress_mode {
        IngressMode::TailscaleServe { host } => Some(host.as_str()),
        IngressMode::Local
        | IngressMode::SshAttach { .. }
        | IngressMode::EncryptedRemote { .. } => None,
    };

    if is_boot_hold_blocked(state, &parts.method, &decoded_path, &body_bytes, proxy_only) {
        return Ok(boxed_response(attach_cookie(
            boot_hold_response(csp_host_ref, skip_csp),
            set_cookie,
        )));
    }

    if !proxy_only
        && state.db.is_some()
        && parts.method == Method::POST
        && decoded_path == "/api/af/gc"
    {
        state.af_cli_probe.refresh().await;
    }

    if !proxy_only
        && state.db.is_some()
        && capability::match_route(&parts.method, &decoded_path).is_some()
        && let Some(resp) = capability::gate(
            &parts.method,
            &decoded_path,
            &capability_probe(state),
            csp_host_ref,
            skip_csp,
        )
    {
        let resp = if capability::match_route(&parts.method, &decoded_path).is_some_and(|row| {
            matches!(
                row.capability,
                capability::Capability::PersonalDeviceQuery
                    | capability::Capability::SessionsCompletionChecks
                    | capability::Capability::SessionsHumanChecks
            )
        }) {
            crate::routes_batch3::connectors_runtime::with_no_store(resp)
        } else {
            resp
        };
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    let host_resources = if !proxy_only
        && matches!(parts.method, Method::GET | Method::HEAD)
        && decoded_path == "/api/host/status"
        && actor != "anonymous"
        && actor != "proxy"
    {
        let scope = match &ingress_mode {
            IngressMode::EncryptedRemote { session } => session.recall_project_scope(),
            _ => crate::mobile_project_guard::actor_read_scope(&actor),
        };
        Some(
            state
                .host_resources
                .sample_for_scope(state.db.as_ref(), &scope)
                .await,
        )
    } else {
        None
    };
    let wave0_ctx = Wave0Context {
        version: &state.config.version,
        started_at: state.started_at,
        instance_id: &state.config.instance_id,
        host_state: &state.host_state,
        headless_host: state.config.headless_host,
        resume_handler: state.resume_handler.as_ref(),
        csp_host: csp_host_ref,
        skip_csp,
        proxy_only,
        has_upstream: state.upstream.is_some(),
        host_resources,
    };
    if let Some(resp) = try_handle_wave0(&parts.method, &decoded_path, &wave0_ctx).await {
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    if !proxy_only
        && matches!(parts.method, Method::GET | Method::HEAD)
        && decoded_path == "/readyz"
    {
        let resp = handle_readyz(&ReadyzContext {
            db: state.db.as_ref(),
            realtime: &state.batch4_state,
            host_state: &state.host_state,
            version: &state.config.version,
            instance_id: &state.config.instance_id,
            csp_host: csp_host_ref,
            skip_csp,
        })
        .await;
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    if !proxy_only
        && (state.upstream.is_none() || state.db.is_some())
        && let Some(resp) = try_handle_well_known(
            &parts.method,
            &decoded_path,
            &WellKnownContext {
                host_mode: state.host_state.current_mode(),
                version: &state.config.version,
                instance_id: &state.config.instance_id,
                data_dir: state.data_dir.as_deref(),
                csp_host: csp_host_ref,
                skip_csp,
                tailscale_ingress: tailscale_ingress_host.is_some(),
            },
        )
    {
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    if !proxy_only
        && let Some(manager) = &state.qa_browser
        && let Some(resp) = handle_local_qa(
            &parts.method,
            &decoded_path,
            QaContext {
                manager,
                db: state.db.as_ref(),
                raw_query: parts.uri.query(),
                body: &body_bytes,
                csp_host: csp_host_ref,
                skip_csp,
            },
        )
        .await
    {
        if resp.status().is_success()
            && parts.method == Method::POST
            && let Some(rest) = decoded_path.strip_prefix("/api/qa/mobile/devices/")
        {
            let segs: Vec<&str> = rest.split('/').collect();
            if segs.len() >= 3 && matches!(segs[2], "boot" | "launch" | "input" | "element-action")
            {
                state.publish_qa_mobile_activity(Some(segs[0]), Some(segs[1]), segs[2]);
            }
        }
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    if !proxy_only && let Some(data_dir) = state.data_dir.as_ref() {
        if let Some(resp) = try_handle_hill_climb_runs(
            &parts.method,
            &decoded_path,
            &HillClimbContext {
                data_dir,
                raw_query: parts.uri.query(),
                csp_host: csp_host_ref,
                skip_csp,
            },
        )
        .await
        {
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                parts.method == Method::HEAD,
            ));
        }
        if let Some(resp) = try_handle_oncall_repro(
            &parts.method,
            &decoded_path,
            &OncallReproContext {
                data_dir,
                db: state.db.as_ref(),
                host_mode: state.host_state.current_mode(),
                actor: &actor,
                raw_query: parts.uri.query(),
                body: &body_bytes,
                csp_host: csp_host_ref,
                skip_csp,
                class_b_off: is_oncall_repro_disabled(),
            },
        )
        .await
        {
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                parts.method == Method::HEAD,
            ));
        }
    }

    if !proxy_only
        && let Some(resp) = try_handle_lsp_with_query(
            &parts.method,
            &decoded_path,
            parts.uri.query(),
            &LspRouteContext {
                manager: &state.lsp_manager,
                host_mode: state.host_state.current_mode(),
                ingress_mode: &ingress_mode,
                actor: &actor,
                body: &body_bytes,
                csp_host: csp_host_ref,
                skip_csp,
            },
        )
        .await
    {
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    if !proxy_only && let (Some(db), Some(data_dir)) = (state.db.as_ref(), state.data_dir.as_ref())
    {
        if state.upstream.is_none() {
            let batch4_ctx = Batch4HttpContext {
                db,
                realtime: &state.batch4_state,
                computer_use: &state.computer_use,
                batch3: &state.batch3_state,
                data_dir: Some(data_dir.as_path()),
                install_token: &state.auth.token,
                version: &state.config.version,
                csp_host: csp_host_ref,
                skip_csp,
                raw_query: parts.uri.query(),
                headers: &parts.headers,
                body: &body_bytes,
            };
            if let Some(outcome) =
                try_handle_batch4_http(&parts.method, &decoded_path, &batch4_ctx).await
            {
                match outcome {
                    Batch4HttpOutcome::Buffered(resp) => {
                        return Ok(finalize_local_response(
                            attach_cookie(resp, set_cookie),
                            parts.method == Method::HEAD,
                        ));
                    }
                    Batch4HttpOutcome::Streaming(resp) => {
                        let subscription = if let IngressMode::EncryptedRemote { session } =
                            &ingress_mode
                        {
                            match state
                                .encrypted_remote_hub
                                .lock()
                                .ok()
                                .and_then(|mut hub| {
                                    hub.register_session_subscription(
                                        session,
                                        crate::encrypted_remote_ingress::ChannelKind::Sse,
                                        format!("sse-{}", session.connection_id()),
                                        current_unix_ms(),
                                    )
                                    .ok()
                                })
                                .filter(crate::auth::SessionSubscription::is_active)
                            {
                                Some(session) => Some(session),
                                None => {
                                    return Ok(empty_status_response(StatusCode::UNAUTHORIZED));
                                }
                            }
                        } else if actor.starts_with("mobile:") {
                            match bearer_token(&parts)
                                .and_then(|token| state.batch2_state.mobile_subscription(token))
                                .filter(crate::auth::SessionSubscription::is_active)
                            {
                                Some(session) => Some(session),
                                None => return Ok(empty_status_response(StatusCode::UNAUTHORIZED)),
                            }
                        } else if let Some(attach_sess) = attach_session.as_ref() {
                            match state
                                .ssh_attach
                                .session_subscription(&attach_sess.session_id)
                                .filter(crate::auth::SessionSubscription::is_active)
                            {
                                Some(session) => Some(session),
                                None => return Ok(empty_status_response(StatusCode::UNAUTHORIZED)),
                            }
                        } else {
                            None
                        };
                        let resp = match subscription {
                            Some(session) => resp.map(|body| {
                                BoxBody::new(StreamBody::new(session.guard(BodyStream::new(body))))
                            }),
                            None => resp,
                        };
                        return Ok(attach_cookie(resp, set_cookie));
                    }
                }
            }
        }
        let batch1_recall_scope = crate::mobile_project_guard::ingress_session_scope(
            &ingress_mode,
            &actor,
            bearer_token(&parts),
            |token| state.batch2_state.verify_cds_token(token),
        );
        let ws_connection_id =
            crate::subagent_control::extract_connection_id_header(&parts.headers);
        let batch1_subagent_control = ws_connection_id.as_deref().and_then(|connection_id| {
            build_http_subagent_control(
                state,
                &ingress_mode,
                &actor,
                bearer_token(&parts),
                attach_session.as_ref(),
                &batch1_recall_scope,
                connection_id.to_string(),
            )
        });
        let batch1_ctx = Batch1Context {
            grant: crate::policy_shadow::elevation_grant_for_actor(&actor),
            actor: &actor,
            db,
            af_attach: Some(state.af_attach_read_view()),
            data_dir,
            version: &state.config.version,
            started_at: state.started_at,
            host_state: &state.host_state,
            model_discovery: Some(&state.model_discovery),
            usage_cache: Some(&state.batch2_state.usage_cache),
            csp_host: csp_host_ref,
            skip_csp,
            host_mode: state.host_state.current_mode(),
            raw_query: parts.uri.query(),
            capability_probe: capability_probe(state),
            recall_scope: batch1_recall_scope,
            subagent_control: batch1_subagent_control,
            work_tasks: Some(Arc::clone(state.batch3_state.work_tasks())
                as Arc<dyn crate::session_state::WorkTasksHost>),
            session: Some(&state.batch3_state.session),
        };
        let file_viewer_ctx = crate::file_viewer::FileViewerContext {
            db,
            data_dir,
            ingress_mode: &ingress_mode,
            actor: &actor,
            grant: batch1_ctx.grant,
            recall_scope: &batch1_ctx.recall_scope,
            raw_query: parts.uri.query(),
            headers: &parts.headers,
            csp_host: csp_host_ref,
            skip_csp,
        };
        if let Some(resp) = crate::file_viewer::try_handle_file_viewer(
            &parts.method,
            &decoded_path,
            &file_viewer_ctx,
        )
        .await
        {
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                parts.method == Method::HEAD,
            ));
        }
        if let Some(resp) = try_handle_batch1(
            &parts.method,
            &decoded_path,
            &batch1_ctx,
            &state.batch2_state.setup_status_cache,
        )
        .await
        {
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                parts.method == Method::HEAD,
            ));
        }
        let origin_header = parts
            .headers
            .get(ORIGIN)
            .and_then(|val| val.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let bearer_token = bearer_token(&parts);
        let batch2_ctx = Batch2Context {
            db,
            state: &state.batch2_state,
            server_state: Some(Arc::clone(state)),
            tailscale_serve: Some(&state.tailscale_serve),
            ssh_attach: Some(&state.ssh_attach),
            ingress_mode: &ingress_mode,
            attach_session: attach_session.as_ref(),
            actor: &actor,
            origin: origin_header,
            peer_ip,
            bearer_token,
            tailscale_ingress_host,
            tailscale_authenticated,
            data_dir,
            host_state: &state.host_state,
            model_discovery: Some(&state.model_discovery),
            install_token: &state.auth.token,
            version: &state.config.version,
            port: state.auth.port,
            csp_host: csp_host_ref,
            skip_csp,
            raw_query: parts.uri.query(),
            content_type: parts
                .headers
                .get(CONTENT_TYPE)
                .and_then(|val| val.to_str().ok()),
            body: &body_bytes,
        };
        let batch3_ctx = Batch3Context {
            model_discovery: &state.model_discovery,
            db,
            b2: &state.batch2_state,
            state: &state.batch3_state,
            realtime: &state.batch4_state,
            data_dir,
            host_state: &state.host_state,
            ingress_mode: &ingress_mode,
            actor: &actor,
            install_token: &state.auth.token,
            version: &state.config.version,
            port: state.auth.port,
            csp_host: csp_host_ref,
            skip_csp,
            bearer_token,
            raw_query: parts.uri.query(),
            body: &body_bytes,
        };
        if let Some(resp) =
            block_project_removal_if_held(&parts.method, &decoded_path, &batch3_ctx).await
        {
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                false,
            ));
        }
        if let Some(resp) =
            stop_before_project_removal(&parts.method, &decoded_path, &batch3_ctx).await
        {
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                false,
            ));
        }
        if let Some(resp) = try_handle_batch2(&parts.method, &decoded_path, &batch2_ctx).await {
            if matches!(
                parts.method,
                Method::POST | Method::PUT | Method::PATCH | Method::DELETE
            ) && resp.status().is_success()
            {
                sync_db_events_and_notify(db, &state.batch4_state).await;
                if (decoded_path.starts_with("/api/af/review/")
                    || (matches!(parts.method, Method::PUT | Method::DELETE)
                        && decoded_path.starts_with("/api/af/compositions/")))
                    && let Some(projector) = &state.af_projector
                {
                    projector.notify_refresh();
                }
            }
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                parts.method == Method::HEAD,
            ));
        }
        let request_grant = parts
            .extensions
            .get::<crate::personal_access::PersonalAssistGrant>()
            .cloned();
        let dispatch = try_handle_batch3_with_headers(
            &parts.method,
            &decoded_path,
            Some(&parts.headers),
            &batch3_ctx,
        );
        if let Some(resp) = crate::subagent_control::REQUEST_CONNECTION_ID
            .scope(
                ws_connection_id,
                crate::personal_access::REQUEST_GRANT.scope(request_grant, dispatch),
            )
            .await
        {
            if matches!(
                parts.method,
                Method::POST | Method::PUT | Method::PATCH | Method::DELETE
            ) && resp.status().is_success()
            {
                sync_db_events_and_notify(db, &state.batch4_state).await;
            }
            return Ok(finalize_local_response(
                attach_cookie(resp, set_cookie),
                parts.method == Method::HEAD,
            ));
        }
    }

    if !proxy_only
        && (state.web_dir.is_some() || state.db.is_some())
        && let Some(resp) = try_handle_static_web(
            &parts.method,
            &decoded_path,
            state.web_dir.as_deref(),
            csp_host_ref,
            skip_csp,
        )
    {
        return Ok(finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        ));
    }

    if matches!(ingress_mode, IngressMode::EncryptedRemote { .. }) {
        return Ok(finalize_local_response(
            not_found_response(csp_host_ref, skip_csp),
            parts.method == Method::HEAD,
        ));
    }

    match &state.upstream {
        Some(upstream) => {
            let dedup_set_cookie = set_cookie.is_some();
            let reconstructed = Request::from_parts(parts, body_bytes);
            match forward_request_outcome(
                upstream,
                reconstructed,
                ProxyForwardOpts {
                    rust_port: state.auth.port,
                    csp_host: csp_host_ref,
                    skip_csp,
                    strip_token: strip_query_token,
                    dedup_set_cookie,
                    peer_closed,
                },
            )
            .await
            {
                ForwardOutcome::Response(resp) => Ok(attach_cookie(resp, set_cookie)),
                ForwardOutcome::ClientDisconnected => Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "client disconnected",
                )),
            }
        }
        None if proxy_only => Ok(finalize_local_response(
            json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid token",
                csp_host_ref,
                skip_csp,
            ),
            parts.method == Method::HEAD,
        )),
        None => Ok(finalize_local_response(
            attach_cookie(not_found_response(csp_host_ref, skip_csp), set_cookie),
            parts.method == Method::HEAD,
        )),
    }
}

fn build_http_subagent_control(
    state: &Arc<ServerState>,
    ingress_mode: &IngressMode,
    actor: &str,
    bearer: Option<&str>,
    attach_session: Option<&crate::auth::VerifiedAttachSession>,
    recall_scope: &crate::approved_recall::RecallScope,
    connection_id: String,
) -> Option<crate::subagent_control::HttpSubagentControl> {
    let Ok(scope) = recall_scope.as_ref() else {
        return None;
    };
    if matches!(ingress_mode, IngressMode::EncryptedRemote { .. }) {
        return None;
    }
    let (principal, writable) = if actor == crate::routes_batch2::SCOPE_MOBILE_STANDARD {
        let verified = bearer
            .and_then(|token| state.batch2_state.verify_cds_token(token))
            .filter(|sess| sess.scope == crate::routes_batch2::SCOPE_MOBILE_STANDARD)?;
        (
            Some(crate::subagent_control::PrincipalKey::Mobile(
                verified.session_id,
            )),
            true,
        )
    } else if actor == crate::routes_batch2::SCOPE_MOBILE_READONLY {
        (None, false)
    } else if let IngressMode::SshAttach { .. } = ingress_mode {
        let attach_id = attach_session
            .map(|sess| sess.session_id.as_str())
            .or_else(|| actor.strip_prefix("ssh_attach:"))?;
        let active = state
            .ssh_attach
            .session_subscription(attach_id)
            .is_some_and(|sub| sub.is_active());
        if !active {
            return None;
        }
        (
            Some(crate::subagent_control::PrincipalKey::Attach(
                attach_id.to_string(),
            )),
            true,
        )
    } else if crate::oncall_repro::is_owner_approval_actor(actor) {
        (Some(crate::subagent_control::PrincipalKey::Local), true)
    } else {
        (None, false)
    };
    if !writable {
        return None;
    }
    Some(crate::subagent_control::HttpSubagentControl::new(
        Arc::clone(&state.batch3_state.session.subagent_control),
        principal,
        connection_id,
        true,
        scope.clone(),
    ))
}

fn build_ws_subagent_control(
    state: &Arc<ServerState>,
    ingress_mode: &IngressMode,
    actor: &str,
    bearer: Option<&str>,
    mobile_ticket: Option<&str>,
    attach_session: Option<&crate::auth::VerifiedAttachSession>,
) -> Option<Arc<crate::subagent_control::WsSubagentControl>> {
    if matches!(ingress_mode, IngressMode::EncryptedRemote { .. }) {
        return None;
    }
    let coordinator = Arc::clone(&state.batch3_state.session.subagent_control);
    if let Some(session_id) = mobile_ticket {
        let verified = state
            .batch2_state
            .verified_mobile_session_by_id(session_id)
            .filter(|sess| sess.scope == crate::routes_batch2::SCOPE_MOBILE_STANDARD)?;
        let sid = verified.session_id.clone();
        let b2 = Arc::clone(&state.batch2_state);
        let access_check: crate::subagent_control::WsAccessChecker = Arc::new(move || {
            b2.verified_mobile_session_by_id(&sid)
                .filter(|sess| sess.scope == crate::routes_batch2::SCOPE_MOBILE_STANDARD)
                .map(|sess| sess.project_scope())
        });
        return Some(Arc::new(crate::subagent_control::WsSubagentControl::new(
            coordinator,
            crate::subagent_control::PrincipalKey::Mobile(verified.session_id),
            access_check,
        )));
    }
    if actor == crate::routes_batch2::SCOPE_MOBILE_STANDARD {
        let verified = bearer
            .and_then(|token| state.batch2_state.verify_cds_token(token))
            .filter(|sess| sess.scope == crate::routes_batch2::SCOPE_MOBILE_STANDARD)?;
        let sid = verified.session_id.clone();
        let b2 = Arc::clone(&state.batch2_state);
        let access_check: crate::subagent_control::WsAccessChecker = Arc::new(move || {
            b2.verified_mobile_session_by_id(&sid)
                .filter(|sess| sess.scope == crate::routes_batch2::SCOPE_MOBILE_STANDARD)
                .map(|sess| sess.project_scope())
        });
        return Some(Arc::new(crate::subagent_control::WsSubagentControl::new(
            coordinator,
            crate::subagent_control::PrincipalKey::Mobile(verified.session_id),
            access_check,
        )));
    }
    if actor == crate::routes_batch2::SCOPE_MOBILE_READONLY {
        return None;
    }
    if let IngressMode::SshAttach { .. } = ingress_mode {
        let attach_id = attach_session
            .map(|sess| sess.session_id.as_str())
            .or_else(|| actor.strip_prefix("ssh_attach:"))?
            .to_string();
        let ssh_attach = Arc::clone(&state.ssh_attach);
        let aid = attach_id.clone();
        let access_check: crate::subagent_control::WsAccessChecker = Arc::new(move || {
            ssh_attach
                .session_subscription(&aid)
                .is_some_and(|sub| sub.is_active())
                .then_some(crate::approved_recall::RecallProjectScope::Unrestricted)
        });
        return Some(Arc::new(crate::subagent_control::WsSubagentControl::new(
            coordinator,
            crate::subagent_control::PrincipalKey::Attach(attach_id),
            access_check,
        )));
    }
    if crate::oncall_repro::is_owner_approval_actor(actor) {
        let access_check: crate::subagent_control::WsAccessChecker =
            Arc::new(|| Some(crate::approved_recall::RecallProjectScope::Unrestricted));
        return Some(Arc::new(crate::subagent_control::WsSubagentControl::new(
            coordinator,
            crate::subagent_control::PrincipalKey::Local,
            access_check,
        )));
    }
    None
}

fn attach_cookie<B>(mut response: Response<B>, set_cookie: Option<String>) -> Response<B> {
    if let Some(cookie) = set_cookie
        && let Ok(val) = HeaderValue::from_str(&cookie)
    {
        response.headers_mut().append(SET_COOKIE, val);
    }
    response
}

fn is_disallowed_compat_ip(ip: IpAddr) -> bool {
    if crate::http_primitives::is_forbidden_ip(ip) {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_documentation() || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            segs[0] == 0x2001 && segs[1] == 0x0db8
        }
    }
}

#[derive(Debug)]
struct DisallowedCompatDnsAddress;

impl std::fmt::Display for DisallowedCompatDnsAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MCP destination resolved to a disallowed IP address")
    }
}

impl std::error::Error for DisallowedCompatDnsAddress {}

struct CompatPublicDnsResolver;

impl reqwest::dns::Resolve for CompatPublicDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send + Sync>)?;
            let public_addrs: Vec<SocketAddr> = resolved
                .filter(|addr| !is_disallowed_compat_ip(addr.ip()))
                .collect();
            if public_addrs.is_empty() {
                return Err(Box::new(DisallowedCompatDnsAddress)
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: reqwest::dns::Addrs = Box::new(public_addrs.into_iter());
            Ok(iter)
        })
    }
}

struct ReqwestMcpHttpsForwarder {
    client: reqwest::Client,
}

impl crate::mcp_schema_compat::McpHttpForwarder for ReqwestMcpHttpsForwarder {
    fn forward(
        &self,
        request: crate::mcp_schema_compat::McpHttpForwardRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<crate::mcp_schema_compat::McpHttpForwardResponse, String>,
                > + Send
                + 'static,
        >,
    > {
        let client = self.client.clone();
        Box::pin(async move {
            let parsed_url = url::Url::parse(&request.url).map_err(|err| err.to_string())?;
            if parsed_url.scheme() != "https" {
                return Err("HTTPS forwarder requires https scheme".to_string());
            }
            match parsed_url.host() {
                Some(url::Host::Ipv4(ip)) if is_disallowed_compat_ip(IpAddr::V4(ip)) => {
                    return Err("disallowed IPv4 MCP destination".to_string());
                }
                Some(url::Host::Ipv6(ip)) if is_disallowed_compat_ip(IpAddr::V6(ip)) => {
                    return Err("disallowed IPv6 MCP destination".to_string());
                }
                None => return Err("missing MCP host".to_string()),
                _ => {}
            }
            let method = reqwest::Method::from_bytes(request.method.as_str().as_bytes())
                .map_err(|err| err.to_string())?;
            let mut builder = client.request(method, parsed_url);
            let mut has_accept = false;
            for (name, value) in request.headers {
                if name.eq_ignore_ascii_case("accept") {
                    has_accept = true;
                }
                if let (Ok(hn), Ok(hv)) = (
                    reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                    reqwest::header::HeaderValue::from_str(&value),
                ) {
                    builder = builder.header(hn, hv);
                }
            }
            if !has_accept {
                builder = builder.header(
                    reqwest::header::ACCEPT,
                    "application/json, text/event-stream",
                );
            }
            if !request.body.is_empty() {
                builder = builder.body(request.body);
            }
            let op_timeout = if request.buffer_response {
                crate::mcp_schema_compat::COMPAT_TOOLS_LIST_TIMEOUT
            } else {
                crate::mcp_schema_compat::COMPAT_TOOL_CALL_TIMEOUT
            };
            let resp = tokio::time::timeout(op_timeout, builder.send())
                .await
                .map_err(|_| "upstream response timed out".to_string())?
                .map_err(|err| err.to_string())?;
            let status =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let mut headers = Vec::new();
            let mut is_sse = false;
            for (name, value) in resp.headers() {
                if let Ok(val) = value.to_str() {
                    if name.as_str().eq_ignore_ascii_case("content-type")
                        && val.to_ascii_lowercase().contains("text/event-stream")
                    {
                        is_sse = true;
                    }
                    headers.push((name.as_str().to_string(), val.to_string()));
                }
            }
            let body = if !request.buffer_response && is_sse {
                let stream = futures_util::stream::unfold(resp, |mut r| async move {
                    match r.chunk().await {
                        Ok(Some(chunk)) => Some((Ok(chunk), r)),
                        Ok(None) => None,
                        Err(err) => Some((Err(err.to_string()), r)),
                    }
                });
                crate::mcp_schema_compat::McpHttpForwardBody::Stream(Box::pin(stream))
            } else {
                let mut resp = resp;
                let collect = async {
                    let mut buf = bytes::BytesMut::new();
                    while let Some(chunk) = resp.chunk().await.map_err(|err| err.to_string())? {
                        if buf.len().saturating_add(chunk.len())
                            > crate::mcp_schema_compat::MAX_COMPAT_BODY_BYTES
                        {
                            return Err("upstream response exceeded limit".to_string());
                        }
                        buf.extend_from_slice(&chunk);
                    }
                    Ok::<bytes::Bytes, String>(buf.freeze())
                };
                let bytes = tokio::time::timeout(op_timeout, collect)
                    .await
                    .map_err(|_| "upstream body timed out".to_string())??;
                crate::mcp_schema_compat::McpHttpForwardBody::Buffered(bytes)
            };
            Ok(crate::mcp_schema_compat::McpHttpForwardResponse {
                status,
                headers,
                body,
            })
        })
    }
}

pub fn ensure_mcp_https_compat_forwarder() {
    if let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .dns_resolver(Arc::new(CompatPublicDnsResolver))
        .connect_timeout(crate::mcp_schema_compat::COMPAT_CONNECT_TIMEOUT)
        .build()
    {
        crate::mcp_schema_compat::install_https_forwarder(Arc::new(ReqwestMcpHttpsForwarder {
            client,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn resolve_local_mcp_endpoint_supports_specific_and_wildcard_ips() {
        assert_eq!(
            resolve_local_mcp_endpoint(Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)), "0.0.0.0", 4317),
            "http://127.0.0.1:4317/mcp"
        );
        assert_eq!(
            resolve_local_mcp_endpoint(Some(IpAddr::V6(Ipv6Addr::UNSPECIFIED)), "::", 4317),
            "http://[::1]:4317/mcp"
        );
        assert_eq!(
            resolve_local_mcp_endpoint(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), "127.0.0.1", 4317),
            "http://127.0.0.1:4317/mcp"
        );
        assert_eq!(
            resolve_local_mcp_endpoint(Some(IpAddr::V6(Ipv6Addr::LOCALHOST)), "::1", 4317),
            "http://[::1]:4317/mcp"
        );
        assert_eq!(
            resolve_local_mcp_endpoint(
                Some(IpAddr::V4(Ipv4Addr::new(10, 20, 30, 40))),
                "localhost",
                4317,
            ),
            "http://10.20.30.40:4317/mcp"
        );
        assert_eq!(
            resolve_local_mcp_endpoint(
                Some(IpAddr::V6("fd00::12".parse().expect("ipv6"))),
                "localhost",
                4317,
            ),
            "http://[fd00::12]:4317/mcp"
        );
        assert_eq!(
            resolve_local_mcp_endpoint(None, "192.168.1.50", 4317),
            "http://192.168.1.50:4317/mcp"
        );
    }

    #[tokio::test]
    async fn server_boot_revokes_stale_session_work_items_tokens_and_deletes_stale_temp_files() {
        let root =
            std::env::temp_dir().join(format!("af-desk-boot-cleanup-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let tmp_dir = data_dir.join("tmp");
        fs::create_dir_all(&tmp_dir).expect("mkdir tmp");
        fs::create_dir_all(&lock_home).expect("mkdir lock");

        let migrations_dir = af_desk_db::test_support::migrations_dir();
        let db_path = data_dir.join("agentflow.db");
        {
            let pre_db = DeskDb::open(&db_path, Some(&migrations_dir)).expect("open pre_db");
            pre_db
                .issue_mcp_token("stale-wi-tok", "session_work_items", "sess-crashed", None)
                .expect("issue stale wi token");
            pre_db
                .issue_mcp_token("keep-session-tok", "session", "sess-live", None)
                .expect("issue preserved token");
        }
        let stale_file = tmp_dir.join("afdesk-work-items-mcp-crashed-1.json");
        let keep_file = tmp_dir.join("unrelated-keep.json");
        fs::write(&stale_file, "{}").expect("write stale file");
        fs::write(&keep_file, "{}").expect("write keep file");

        let cfg = Config {
            host: "10.20.30.40".to_string(),
            port: 0,
            attach_port: None,
            token: "boot-cleanup-test-token-0123456789abcdef".to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "boot-cleanup-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            migrations_dir: Some(migrations_dir),
            web_dir: None,
            host_mode: HostMode::BootHold,
            headless_host: false,
            enable_ssh_attach: false,
        };
        let state = ServerState::from_config_for_addr(
            cfg,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 20, 30, 40)), 44123),
            None,
        )
        .await
        .expect("boot server state");

        assert_eq!(
            state.batch3_state.local_mcp_endpoint().as_deref(),
            Some("http://10.20.30.40:44123/mcp")
        );
        let db = state.db.as_ref().expect("db opened");
        assert_eq!(
            db.verify_mcp_token("stale-wi-tok")
                .expect("verify stale wi token"),
            None
        );
        assert_eq!(
            db.verify_mcp_token("keep-session-tok")
                .expect("verify keep token"),
            Some(("session".to_string(), "sess-live".to_string()))
        );
        assert!(!stale_file.exists());
        assert!(keep_file.exists());

        state.release_lock();
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn parse_test_bot_fixture_ports_accepts_valid_lists_and_rejects_invalid_entries() {
        assert_eq!(parse_test_bot_fixture_ports("8080"), Ok(vec![8080]));
        assert_eq!(
            parse_test_bot_fixture_ports(" 9090 , 8080, 9090 "),
            Ok(vec![8080, 9090])
        );
        assert_eq!(parse_test_bot_fixture_ports("1,65535"), Ok(vec![1, 65535]));
        for invalid in [
            "",
            "   ",
            "0",
            "8080,0",
            "8080,",
            ",8080",
            "8080,,9090",
            "abc",
            "65536",
            "-1",
            "+80",
        ] {
            assert!(
                parse_test_bot_fixture_ports(invalid).is_err(),
                "expected {invalid:?} to be rejected"
            );
        }
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn allow_test_bot_fixture_port_allows_only_listed_loopback_port() {
        let root =
            std::env::temp_dir().join(format!("af-desk-fixture-port-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");

        let token = "fixture-port-test-token-0123456789abcdef";
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: token.to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "fixture-port-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir),
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            web_dir: None,
            host_mode: HostMode::Normal,
            headless_host: false,
            enable_ssh_attach: false,
        };
        let fake_browser = root.join("fake-browser");
        fs::write(&fake_browser, "#!/bin/sh\nexit 1\n").expect("write fake browser");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fake_browser, fs::Permissions::from_mode(0o755))
                .expect("chmod fake browser");
        }
        let server = spawn_server(cfg, None).await.expect("spawn server");
        server.set_test_live_browser_bin(Some(fake_browser)).await;

        let allowed_port = 45123u16;
        let blocked_port = 45124u16;
        for port in parse_test_bot_fixture_ports(&format!("{allowed_port}")).expect("parse port") {
            server.allow_test_bot_fixture_port(port);
        }

        let allowed_origin = format!("http://127.0.0.1:{allowed_port}");
        let blocked_origin = format!("http://127.0.0.1:{blocked_port}");
        let base = server.url();
        let client = reqwest::Client::new();

        let create_resp = client
            .post(format!("{base}/api/bots"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "slug": "fixture-port-bot",
                "displayName": "Fixture Port Bot",
                "kind": "specialist",
                "role": "ops"
            }))
            .send()
            .await
            .expect("create bot");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let create_body: serde_json::Value = create_resp.json().await.expect("bot json");
        let bot_id = create_body["bot"]["botId"]
            .as_str()
            .expect("botId")
            .to_string();

        let cap_resp = client
            .put(format!("{base}/api/bots/{bot_id}/capabilities"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "capability": "browser.read",
                "scope": {
                    "enabled": true,
                    "allowedOrigins": [allowed_origin, blocked_origin]
                }
            }))
            .send()
            .await
            .expect("grant capability");
        assert_eq!(cap_resp.status(), StatusCode::OK);

        let blocked_resp = client
            .post(format!("{base}/api/bots/{bot_id}/browser/action"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "tool": "browser_open",
                "url": format!("{blocked_origin}/login")
            }))
            .send()
            .await
            .expect("blocked request");
        assert_eq!(blocked_resp.status(), StatusCode::FORBIDDEN);
        let blocked_body: serde_json::Value = blocked_resp.json().await.expect("blocked json");
        assert_eq!(blocked_body["error"]["code"], "blocked_ssrf_destination");

        let allowed_resp = client
            .post(format!("{base}/api/bots/{bot_id}/browser/action"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "tool": "browser_open",
                "url": format!("{allowed_origin}/login")
            }))
            .send()
            .await
            .expect("allowed request");
        assert_eq!(allowed_resp.status(), StatusCode::BAD_GATEWAY);
        let allowed_body: serde_json::Value = allowed_resp.json().await.expect("allowed json");
        assert_eq!(
            allowed_body["error"]["code"], "browser_operation_failed",
            "{allowed_body}"
        );

        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn dispatch_encrypted_remote_http_request_works_without_host_header_and_enforces_guards()
    {
        use crate::encrypted_remote_ingress::{
            ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE, ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE,
            ENCRYPTED_REMOTE_HOST_ADOPTING_CODE, ENCRYPTED_REMOTE_HOST_QUARANTINED_CODE,
            ENCRYPTED_REMOTE_INVALID_FRAME_CODE, ENCRYPTED_REMOTE_PROJECT_SCOPE_DENIED_CODE,
            ENCRYPTED_REMOTE_SESSION_CLOSED_CODE, REMOTE_SCOPE_MOBILE_STANDARD,
            handshake_hub_and_session_for_test,
        };
        use http_body_util::BodyExt;

        async fn read_json(resp: Response<BoxBody>) -> serde_json::Value {
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice(&bytes).unwrap()
        }

        let root = std::env::temp_dir().join(format!(
            "af-desk-encrypted-dispatch-{}",
            uuid::Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "dispatch-test-token-0123456789abcdef".to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "dispatch-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir),
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            web_dir: None,
            host_mode: HostMode::Normal,
            headless_host: false,
            enable_ssh_attach: false,
        };
        let server = spawn_server(cfg, None).await.expect("spawn server");
        let state = server.state();
        let (hub, handle, session) = handshake_hub_and_session_for_test(
            REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a".to_owned()],
            current_unix_ms(),
        );
        *state.encrypted_remote_hub.lock().unwrap() = hub;

        let ok_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::GET,
            "/api/health".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);

        let get_with_body_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::GET,
            "/api/health".parse().unwrap(),
            HeaderMap::new(),
            Bytes::from_static(b"unexpected"),
        )
        .await
        .unwrap();
        assert_eq!(get_with_body_resp.status(), StatusCode::BAD_REQUEST);
        let get_with_body_json = read_json(get_with_body_resp).await;
        assert_eq!(
            get_with_body_json["error"]["code"],
            ENCRYPTED_REMOTE_INVALID_FRAME_CODE
        );
        assert!(
            get_with_body_json["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("body_not_allowed"))
        );

        let head_with_body_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::HEAD,
            "/api/health".parse().unwrap(),
            HeaderMap::new(),
            Bytes::from_static(b"unexpected"),
        )
        .await
        .unwrap();
        assert_eq!(head_with_body_resp.status(), StatusCode::BAD_REQUEST);
        let head_with_body_bytes = head_with_body_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        assert!(head_with_body_bytes.is_empty());

        let mut with_host = HeaderMap::new();
        with_host.insert(HOST, HeaderValue::from_static("127.0.0.1:4317"));
        let host_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::GET,
            "/api/health".parse().unwrap(),
            with_host,
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(host_resp.status(), StatusCode::FORBIDDEN);
        let host_json = read_json(host_resp).await;
        assert_eq!(
            host_json["error"]["code"],
            ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE
        );

        let switch_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::POST,
            "/api/sessions/s1/switch-account".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(switch_resp.status(), StatusCode::FORBIDDEN);
        let switch_json = read_json(switch_resp).await;
        assert_eq!(
            switch_json["error"]["code"],
            ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE
        );

        let scope_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::POST,
            "/api/sessions".parse().unwrap(),
            HeaderMap::new(),
            Bytes::from_static(br#"{"project":{"projectId":"proj-b"}}"#),
        )
        .await
        .unwrap();
        assert_eq!(scope_resp.status(), StatusCode::FORBIDDEN);
        let scope_json = read_json(scope_resp).await;
        assert_eq!(
            scope_json["error"]["code"],
            ENCRYPTED_REMOTE_PROJECT_SCOPE_DENIED_CODE
        );

        state.host_state.mark_resumed(HostMode::Quarantine);
        let q_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::GET,
            "/api/health".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(q_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let q_json = read_json(q_resp).await;
        assert_eq!(
            q_json["error"]["code"],
            ENCRYPTED_REMOTE_HOST_QUARANTINED_CODE
        );

        state.host_state.mark_resumed(HostMode::Adopting);
        let a_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::GET,
            "/api/health".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(a_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let a_json = read_json(a_resp).await;
        assert_eq!(a_json["error"]["code"], ENCRYPTED_REMOTE_HOST_ADOPTING_CODE);

        state.host_state.mark_resumed(HostMode::Normal);
        assert!(handle.close());
        let closed_resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session,
            Method::GET,
            "/api/health".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(closed_resp.status(), StatusCode::UNAUTHORIZED);
        let closed_json = read_json(closed_resp).await;
        assert_eq!(
            closed_json["error"]["code"],
            ENCRYPTED_REMOTE_SESSION_CLOSED_CODE
        );

        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn dispatch_encrypted_remote_ws_ticket_blocked_at_allowlist_and_batch2_handler() {
        use crate::encrypted_remote_ingress::{
            ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE, REMOTE_SCOPE_DESKTOP_ATTACH,
            handshake_hub_and_session_for_test,
        };
        use http_body_util::BodyExt;

        let root = std::env::temp_dir().join(format!(
            "af-desk-encrypted-wsticket-{}",
            uuid::Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "wsticket-test-token-0123456789abcdef".to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "wsticket-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            web_dir: None,
            host_mode: HostMode::Normal,
            headless_host: false,
            enable_ssh_attach: false,
        };
        let server = spawn_server(cfg, None).await.expect("spawn server");
        let state = server.state();
        let (hub, _handle, session) = handshake_hub_and_session_for_test(
            REMOTE_SCOPE_DESKTOP_ATTACH,
            vec!["proj-a".to_owned()],
            current_unix_ms(),
        );
        *state.encrypted_remote_hub.lock().unwrap() = hub;

        let resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session.clone(),
            Method::POST,
            "/api/auth/ws-ticket".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body: serde_json::Value =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["error"]["code"], ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE);

        let ingress_mode = IngressMode::EncryptedRemote { session };
        let db = state.db.as_ref().unwrap();
        let b2_ctx = Batch2Context {
            db,
            state: &state.batch2_state,
            server_state: Some(Arc::clone(&state)),
            tailscale_serve: Some(&state.tailscale_serve),
            ssh_attach: Some(&state.ssh_attach),
            ingress_mode: &ingress_mode,
            attach_session: None,
            actor: REMOTE_SCOPE_DESKTOP_ATTACH,
            origin: None,
            peer_ip: None,
            bearer_token: None,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &data_dir,
            host_state: &state.host_state,
            model_discovery: Some(&state.model_discovery),
            install_token: &state.auth.token,
            version: &state.config.version,
            port: state.auth.port,
            csp_host: None,
            skip_csp: false,
            raw_query: None,
            content_type: None,
            body: b"",
        };
        let handler_resp = try_handle_batch2(&Method::POST, "/api/auth/ws-ticket", &b2_ctx)
            .await
            .expect("batch2 handles /api/auth/ws-ticket");
        assert_eq!(handler_resp.status(), StatusCode::FORBIDDEN);
        let handler_json: serde_json::Value =
            serde_json::from_slice(&handler_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(handler_json["error"]["code"], "forbidden");

        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn dispatch_encrypted_remote_blocks_legacy_upstream_fallback() {
        use crate::encrypted_remote_ingress::{
            REMOTE_SCOPE_MOBILE_STANDARD, handshake_hub_and_session_for_test,
        };
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = Arc::clone(&hits);
        let upstream_task = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                hits_task.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 512];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await;
            }
        });

        let root = std::env::temp_dir().join(format!(
            "af-desk-encrypted-noproxy-{}",
            uuid::Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "noproxy-test-token-0123456789abcdef".to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "noproxy-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: Some(format!("http://{upstream_addr}")),
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir),
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            web_dir: None,
            host_mode: HostMode::Normal,
            headless_host: false,
            enable_ssh_attach: false,
        };
        let server = spawn_server(cfg, None).await.expect("spawn server");
        let state = server.state();
        let (hub, _handle, session) = handshake_hub_and_session_for_test(
            REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a".to_owned()],
            current_unix_ms(),
        );
        *state.encrypted_remote_hub.lock().unwrap() = hub;

        let resp = dispatch_encrypted_remote_http_request(
            Arc::clone(&state),
            session,
            Method::GET,
            "/api/ag-ui/bots/bot-1/stream".parse().unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        upstream_task.abort();
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn dispatch_encrypted_remote_ws_open_bridges_events_and_cancels_on_cutover_and_revocation()
     {
        use crate::encrypted_remote_ingress::{
            EncryptedRemoteTestPeer, REMOTE_SCOPE_MOBILE_STANDARD, RemoteIngressError,
            TunnelWsOpen, ValidatedTunnelFrame,
        };
        use af_protocol::{RemoteFrameKind, RemoteInnerFrame};

        let now_ms = current_unix_ms();
        let (peer, mut hub) = EncryptedRemoteTestPeer::new(
            "host-ws-test",
            "dev-ws",
            REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a".to_owned()],
            now_ms,
        );
        let (_h1, gen1) = peer.connect_encrypted(&mut hub, "conn-ws-1", 1, 0x81, now_ms);
        let ws_open_json = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws?fromSeq=0".to_owned(),
            headers: vec![],
            from_seq: Some(0),
        })
        .unwrap();
        let ws_frame1 =
            RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 10, 1, ws_open_json.clone()).unwrap();
        let validated1 = hub
            .parse_and_validate_inner_frame(&gen1, HostMode::Normal, &ws_frame1, now_ms)
            .unwrap();

        let root =
            std::env::temp_dir().join(format!("af-desk-encrypted-wsopen-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "wsopen-test-token-0123456789abcdef".to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "wsopen-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir),
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            web_dir: None,
            host_mode: HostMode::Normal,
            headless_host: false,
            enable_ssh_attach: false,
        };
        let server = spawn_server(cfg, None).await.expect("spawn server");
        let state = server.state();
        *state.encrypted_remote_hub.lock().unwrap() = hub;

        let mut ws1 =
            dispatch_encrypted_remote_ws_open(Arc::clone(&state), gen1.clone(), validated1)
                .await
                .expect("ws open succeeds without Connection: Upgrade");
        assert!(ws1.is_active());
        assert_eq!(ws1.path(), "/ws");
        assert_eq!(ws1.stream_id(), 10);
        assert_eq!(ws1.from_seq(), Some(0));

        let hello_raw = tokio::time::timeout(std::time::Duration::from_secs(2), ws1.recv_text())
            .await
            .expect("hello timeout")
            .expect("hello frame");
        let hello: serde_json::Value = serde_json::from_str(&hello_raw).unwrap();
        assert_eq!(hello["type"], "hello");

        let registered_bad_frame =
            RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 11, 2, ws_open_json.clone()).unwrap();
        {
            let mut hub = state.encrypted_remote_hub.lock().unwrap();
            hub.parse_and_validate_inner_frame(
                &gen1,
                HostMode::Normal,
                &registered_bad_frame,
                now_ms,
            )
            .unwrap();
            assert_eq!(hub.open_stream_count(&gen1), 2);
        }
        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
        let bad_hdr_err = match dispatch_encrypted_remote_ws_open(
            Arc::clone(&state),
            gen1.clone(),
            ValidatedTunnelFrame::WsOpen {
                stream_id: 11,
                path: "/ws".to_owned(),
                query: None,
                sanitized_headers: bad_headers,
                from_seq: None,
            },
        )
        .await
        {
            Ok(_) => panic!("Connection header must be rejected"),
            Err(err) => err,
        };
        assert!(matches!(
            bad_hdr_err,
            RemoteIngressError::ForbiddenHeader("connection")
        ));
        assert_eq!(
            state
                .encrypted_remote_hub
                .lock()
                .unwrap()
                .open_stream_count(&gen1),
            1
        );

        let live_err = match dispatch_encrypted_remote_ws_open(
            Arc::clone(&state),
            gen1.clone(),
            ValidatedTunnelFrame::WsOpen {
                stream_id: 12,
                path: "/ws/live-surface".to_owned(),
                query: None,
                sanitized_headers: HeaderMap::new(),
                from_seq: None,
            },
        )
        .await
        {
            Ok(_) => panic!("/ws/live-surface must be rejected"),
            Err(err) => err,
        };
        assert!(matches!(live_err, RemoteIngressError::ForbiddenRoute(_)));
        assert_eq!(
            state
                .encrypted_remote_hub
                .lock()
                .unwrap()
                .open_stream_count(&gen1),
            1
        );

        let (_h2, gen2) = {
            let mut hub = state.encrypted_remote_hub.lock().unwrap();
            peer.connect_encrypted(&mut hub, "conn-ws-2", 2, 0x82, now_ms)
        };
        tokio::time::timeout(std::time::Duration::from_secs(2), ws1.wait_cancelled())
            .await
            .expect("cutover must cancel previous generation ws");
        assert!(!ws1.is_active());
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(2), ws1.next_event())
                .await
                .expect("cutover close event timeout"),
            Some(EncryptedRemoteWsEvent::Closed(Some(4001)))
        );
        assert_eq!(ws1.close_code(), Some(4001));
        assert!(ws1.send_text(r#"{"type":"ping"}"#).await.is_err());

        let stale_err = match dispatch_encrypted_remote_ws_open(
            Arc::clone(&state),
            gen1,
            ValidatedTunnelFrame::WsOpen {
                stream_id: 13,
                path: "/ws".to_owned(),
                query: None,
                sanitized_headers: HeaderMap::new(),
                from_seq: None,
            },
        )
        .await
        {
            Ok(_) => panic!("stale generation must be rejected"),
            Err(err) => err,
        };
        assert!(matches!(
            stale_err,
            RemoteIngressError::StaleConnectionGeneration { .. }
        ));

        let ws_frame2 =
            RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 20, 1, ws_open_json).unwrap();
        let validated2 = {
            let mut hub = state.encrypted_remote_hub.lock().unwrap();
            hub.parse_and_validate_inner_frame(&gen2, HostMode::Normal, &ws_frame2, now_ms)
                .unwrap()
        };
        let mut ws2 = dispatch_encrypted_remote_ws_open(Arc::clone(&state), gen2, validated2)
            .await
            .expect("gen2 ws open succeeds");
        let hello2_raw = tokio::time::timeout(std::time::Duration::from_secs(2), ws2.recv_text())
            .await
            .expect("hello2 timeout")
            .expect("hello2 frame");
        let hello2: serde_json::Value = serde_json::from_str(&hello2_raw).unwrap();
        assert_eq!(hello2["type"], "hello");

        state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .revoke_device("dev-ws", current_unix_ms())
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), ws2.wait_cancelled())
            .await
            .expect("revocation must cancel ws2");
        assert!(!ws2.is_active());
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(2), ws2.next_event())
                .await
                .expect("revocation close event timeout"),
            Some(EncryptedRemoteWsEvent::Closed(Some(4001)))
        );
        assert_eq!(ws2.close_code(), Some(4001));

        ws1.close().await;
        ws2.close().await;
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    fn copy_server_migrations_filtered(
        dest: &Path,
        include: impl Fn(&str) -> bool,
        override_sql: impl Fn(&str, String) -> String,
    ) {
        let src = af_desk_db::test_support::migrations_dir();
        for entry in fs::read_dir(&src).expect("read migrations dir") {
            let entry = entry.expect("migration entry");
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name == "meta" || !include(name) {
                continue;
            }
            let sql_path = path.join("migration.sql");
            if !sql_path.is_file() {
                continue;
            }
            let target_dir = dest.join(name);
            fs::create_dir_all(&target_dir).expect("create target migration dir");
            let sql = fs::read_to_string(&sql_path).expect("read migration sql");
            fs::write(target_dir.join("migration.sql"), override_sql(name, sql))
                .expect("write target migration sql");
        }
    }

    fn boot_origin_test_config(
        data_dir: PathBuf,
        lock_home: PathBuf,
        migrations_dir: PathBuf,
        legacy_upstream: Option<String>,
    ) -> Config {
        Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "origin-boot-test-token-0123456789abcdef".to_string(),
            version: "0.0.0-test".to_string(),
            instance_id: "origin-boot-test".to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream,
            shadow_log: None,
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir),
            migrations_dir: Some(migrations_dir),
            web_dir: None,
            host_mode: HostMode::BootHold,
            headless_host: false,
            enable_ssh_attach: false,
        }
    }

    #[tokio::test]
    async fn server_boot_interrupted_fresh_db_and_lost_marker_restart_never_escalate_origin() {
        let root = std::env::temp_dir().join(format!(
            "af-desk-origin-boot-guard-{}",
            uuid::Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let failing_mig = root.join("failing-migrations");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");
        copy_server_migrations_filtered(
            &failing_mig,
            |_| true,
            |name, mut sql| {
                if name == "20261231090000_session_limit_notifications" {
                    sql.push_str(
                        "\n--> statement-breakpoint\n\
                         INSERT INTO desk_flags (key, value, updated_at) VALUES (NULL, NULL, NULL);",
                    );
                }
                sql
            },
        );
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 44124);

        let failed_boot = ServerState::from_config_for_addr(
            boot_origin_test_config(data_dir.clone(), lock_home.clone(), failing_mig, None),
            addr,
            None,
        )
        .await;
        assert!(failed_boot.is_err());
        assert!(!data_dir.join("agentflow.db").exists());
        assert!(!data_dir.join("settings.json").exists());

        let migrations = af_desk_db::test_support::migrations_dir();
        let state = ServerState::from_config_for_addr(
            boot_origin_test_config(
                data_dir.clone(),
                lock_home.clone(),
                migrations.clone(),
                None,
            ),
            addr,
            None,
        )
        .await
        .expect("fresh boot after interrupted creation");
        let db = state.db.as_ref().expect("db opened");
        assert_eq!(
            db.read_limit_resume_install_origin().expect("read origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::VerifiedNewInstall
        );
        let policy = db.resolve_effective_sessions_limit_policy(&data_dir);
        assert!(!policy.allows_auto_resume());
        assert_eq!(
            policy.limit_resume_mode(),
            Some(af_desk_db::settings::LimitResumeMode::Notify)
        );
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
            )?;
            Ok(())
        })
        .expect("simulate lost origin marker");
        let _ = fs::remove_file(data_dir.join("settings.json"));
        let _ = state.shutdown_tx.send(true);
        state.release_lock();
        drop(state);

        let restarted = ServerState::from_config_for_addr(
            boot_origin_test_config(
                data_dir.clone(),
                lock_home.clone(),
                migrations.clone(),
                None,
            ),
            addr,
            None,
        )
        .await
        .expect("restart with lost marker");
        let restarted_db = restarted.db.as_ref().expect("restarted db");
        assert_eq!(
            restarted_db
                .read_limit_resume_install_origin()
                .expect("lost origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::Unknown
        );
        let lost_policy = restarted_db.resolve_effective_sessions_limit_policy(&data_dir);
        assert_eq!(
            lost_policy,
            af_desk_db::settings::EffectiveSessionsLimitPolicy::Withheld(
                af_desk_db::settings::LimitResumePolicyBlockReason::InstallOriginUnknown
            )
        );
        assert!(!lost_policy.allows_auto_resume());
        assert!(!data_dir.join("settings.json").exists());
        let _ = restarted.shutdown_tx.send(true);
        restarted.release_lock();
        drop(restarted);

        let empty_data = root.join("empty-db-data");
        let empty_lock = root.join("empty-db-lock");
        fs::create_dir_all(&empty_data).expect("mkdir empty data");
        fs::create_dir_all(&empty_lock).expect("mkdir empty lock");
        fs::File::create(empty_data.join("agentflow.db")).expect("create 0-byte db");
        let empty_boot = ServerState::from_config_for_addr(
            boot_origin_test_config(empty_data.clone(), empty_lock, migrations, None),
            addr,
            None,
        )
        .await
        .expect("boot with preexisting empty db");
        let empty_db = empty_boot.db.as_ref().expect("empty db");
        assert_eq!(
            empty_db
                .read_limit_resume_install_origin()
                .expect("empty db origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::Unknown
        );
        let empty_policy = empty_db.resolve_effective_sessions_limit_policy(&empty_data);
        assert!(!empty_policy.allows_auto_resume());
        assert!(!empty_data.join("settings.json").exists());
        let _ = empty_boot.shutdown_tx.send(true);
        empty_boot.release_lock();
        drop(empty_boot);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn server_boot_preserves_pre_migration_existing_db_and_legacy_upstream_origin() {
        let root = std::env::temp_dir().join(format!(
            "af-desk-origin-boot-preserve-{}",
            uuid::Uuid::new_v4()
        ));
        let pre_data = root.join("pre-data");
        let pre_lock = root.join("pre-lock");
        let pre_mig = root.join("pre-migrations");
        fs::create_dir_all(&pre_data).expect("mkdir pre data");
        fs::create_dir_all(&pre_lock).expect("mkdir pre lock");
        copy_server_migrations_filtered(
            &pre_mig,
            |name| name < "20261231090000_session_limit_notifications",
            |_, sql| sql,
        );
        let pre_db = DeskDb::open(&pre_data.join("agentflow.db"), Some(&pre_mig))
            .expect("seed pre-migration db");
        pre_db.close().expect("close pre db");
        drop(pre_db);

        let migrations = af_desk_db::test_support::migrations_dir();
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 44125);
        let upgraded = ServerState::from_config_for_addr(
            boot_origin_test_config(pre_data.clone(), pre_lock, migrations.clone(), None),
            addr,
            None,
        )
        .await
        .expect("boot upgrading pre-migration db");
        let upgraded_db = upgraded.db.as_ref().expect("upgraded db");
        assert_eq!(
            upgraded_db
                .read_limit_resume_install_origin()
                .expect("upgraded origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        let upgraded_policy = upgraded_db.resolve_effective_sessions_limit_policy(&pre_data);
        assert!(upgraded_policy.allows_auto_resume());
        let _ = upgraded.shutdown_tx.send(true);
        upgraded.release_lock();
        drop(upgraded);

        let legacy_data = root.join("legacy-data");
        let legacy_lock = root.join("legacy-lock");
        fs::create_dir_all(&legacy_data).expect("mkdir legacy data");
        fs::create_dir_all(&legacy_lock).expect("mkdir legacy lock");
        let legacy_boot = ServerState::from_config_for_addr(
            boot_origin_test_config(
                legacy_data.clone(),
                legacy_lock,
                migrations,
                Some("http://127.0.0.1:1".to_string()),
            ),
            addr,
            None,
        )
        .await
        .expect("boot legacy upstream");
        let legacy_db = legacy_boot.db.as_ref().expect("legacy db");
        assert_eq!(
            legacy_db
                .read_limit_resume_install_origin()
                .expect("legacy origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::Unknown
        );
        let _ = legacy_boot.shutdown_tx.send(true);
        legacy_boot.release_lock();
        drop(legacy_boot);

        let _ = fs::remove_dir_all(&root);
    }
}
