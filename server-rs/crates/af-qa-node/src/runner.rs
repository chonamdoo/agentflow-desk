use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::client::{
    ClaimJobRequest, ClaimedJob, ClientError, HealthResponse, LeaseActionResponse,
    PairExchangeRequest, QaNodeClient, RegisterNodeRequest, ReportAttemptRequest,
};
use crate::config::{
    ConfigError, NodeConfig, PublicNodeConfig, default_journal_dir, load_config,
    save_config_atomic, validate_desk_url, validate_node_id, validate_platforms,
};
use crate::executor::{
    ExecutionOutput, QaExecutor, QaJobContext, QaVerdict, format_app_qa_run_id,
    reap_verified_process_group_async,
};
use crate::journal::{JobJournal, JournalEntry, JournalError, JournalState};
use crate::probe::{DeviceProbe, DeviceProbeResult, HygieneFinding, HygieneReport};
use crate::transport::{HttpTailscaleTransport, QaNodeTransport, TransportKind};

pub const DEFAULT_POLL_MS: u64 = 2_000;
pub const DEFAULT_HEARTBEAT_MS: u64 = 5_000;
pub const DEFAULT_LEASE_TTL_MS: u64 = 60_000;
pub const RECOVERY_REPORT_4XX_MAX_ATTEMPTS: u32 = 3;
const STARTED_RETRY_ATTEMPTS: usize = 3;
const GATE_LEASE_CHECK_ATTEMPTS: usize = 3;
const GATE_LEASE_CHECK_BACKOFF: Duration = Duration::from_millis(200);
const GATE_LEASE_CHECK_MAX_TOTAL: Duration = Duration::from_secs(15);
const RECOVERY_REAP_GRACE: Duration = Duration::from_millis(400);

struct RecoverySummary {
    recovered: usize,
    unreaped_platforms: BTreeSet<String>,
}

pub fn gate_lease_check_budget(lease_ttl_ms: u64) -> Duration {
    Duration::from_millis((lease_ttl_ms / 2).max(1)).min(GATE_LEASE_CHECK_MAX_TOTAL)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportDelivery {
    Accepted,
    TerminalRejected,
    ClientErrorExhausted,
    Pending,
}

impl ReportDelivery {
    fn closes_journal(self) -> bool {
        !matches!(self, Self::Pending)
    }
}

enum GateCheck {
    Open,
    CancelRequested,
    LeaseLost,
    Unconfirmed,
}
const STARTED_RETRY_BACKOFF: Duration = Duration::from_millis(100);

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error("account hygiene preflight failed with {0} finding(s)")]
    HygieneBlocked(usize),
}

#[derive(Debug, Clone)]
pub struct PairParams {
    pub url: String,
    pub code: String,
    pub node_id: String,
    pub device_name: String,
    pub config_path: PathBuf,
    pub platforms: Vec<String>,
    pub project_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PairOutcome {
    pub ok: bool,
    pub config_path: String,
    pub config: PublicNodeConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeskHealthCheck {
    pub reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub schema_version: String,
    pub configured: bool,
    pub config_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<PublicNodeConfig>,
    pub devices: DeviceProbeResult,
    pub hygiene: HygieneReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desk_health: Option<DeskHealthCheck>,
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub poll_interval: Duration,
    pub heartbeat_interval: Duration,
    pub lease_ttl_ms: u64,
    pub once: bool,
    pub enforce_hygiene: bool,
    pub journal_dir: PathBuf,
    pub work_dir: PathBuf,
}

impl RunOptions {
    pub fn from_config_path(config_path: &Path) -> Self {
        let journal_dir = default_journal_dir(config_path);
        let work_dir = journal_dir
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("runs");
        Self {
            poll_interval: Duration::from_millis(DEFAULT_POLL_MS),
            heartbeat_interval: Duration::from_millis(DEFAULT_HEARTBEAT_MS),
            lease_ttl_ms: DEFAULT_LEASE_TTL_MS,
            once: false,
            enforce_hygiene: true,
            journal_dir,
            work_dir,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactUploadFailure {
    pub artifact_id: String,
    pub status_code: u16,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RunOnceOutcome {
    Idle,
    HygieneBlocked {
        findings: Vec<HygieneFinding>,
    },
    SkippedAlreadyReserved {
        request_id: String,
        platform: String,
        attempt: i64,
    },
    Cancelled {
        request_id: String,
        platform: String,
        attempt: i64,
        lease_id: String,
    },
    Reported {
        request_id: String,
        platform: String,
        attempt: i64,
        lease_id: String,
        verdict: String,
        artifacts_uploaded: usize,
    },
    LeaseLost {
        request_id: String,
        platform: String,
        attempt: i64,
        lease_id: String,
    },
    ArtifactUploadFailed {
        request_id: String,
        platform: String,
        attempt: i64,
        lease_id: String,
        failure: ArtifactUploadFailure,
        reported_blocked: bool,
    },
}

pub async fn run_pair(params: PairParams) -> Result<PairOutcome, RunnerError> {
    let url = validate_desk_url(&params.url)?;
    let node_id = validate_node_id(&params.node_id)?;
    let platforms = validate_platforms(&params.platforms)?;
    if params.code.trim().is_empty() {
        return Err(RunnerError::Config(ConfigError::InvalidConfig(
            "pair code must not be empty".to_string(),
        )));
    }

    let client = QaNodeClient::new(&url, None)?;
    let exchange_req = PairExchangeRequest {
        code: params.code.trim().to_string(),
        scope: "qa:node".to_string(),
        node_id: node_id.clone(),
        device_name: params.device_name.clone(),
        project_ids: params.project_ids.clone(),
        platforms: platforms.clone(),
    };
    let exchanged = client.pair_exchange(&exchange_req).await?;

    let effective_node_id = exchanged.node_id.unwrap_or(node_id);
    let effective_platforms = if !exchanged.platforms.is_empty() {
        exchanged.platforms
    } else {
        platforms
    };
    let effective_projects = if !exchanged.project_ids.is_empty() {
        exchanged.project_ids
    } else {
        params.project_ids
    };

    let cfg = NodeConfig {
        url,
        node_id: effective_node_id,
        session_id: exchanged.session_id,
        bearer_token: exchanged.session_token,
        device_name: params.device_name,
        platforms: effective_platforms,
        project_ids: effective_projects,
        paired_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
    };
    save_config_atomic(&params.config_path, &cfg)?;

    Ok(PairOutcome {
        ok: true,
        config_path: params.config_path.display().to_string(),
        config: cfg.to_public(),
    })
}

pub async fn run_status(
    config_path: &Path,
    probe: &dyn DeviceProbe,
) -> Result<StatusReport, RunnerError> {
    let devices = probe.probe_devices().await;
    let hygiene = probe.probe_hygiene().await;
    let loaded = match load_config(config_path) {
        Ok(cfg) => Some(cfg),
        Err(ConfigError::NotFound(_)) => None,
        Err(err) => return Err(RunnerError::Config(err)),
    };

    let (public_cfg, desk_health) = match loaded {
        Some(cfg) => {
            let pub_cfg = cfg.to_public();
            let client = QaNodeClient::new(&cfg.url, Some(cfg.bearer_token))?
                .with_timeout(Duration::from_secs(5));
            let check = match client.health().await {
                Ok(health) => DeskHealthCheck {
                    reachable: true,
                    health: Some(health),
                    error: None,
                },
                Err(err) => DeskHealthCheck {
                    reachable: false,
                    health: None,
                    error: Some(err.to_string()),
                },
            };
            (Some(pub_cfg), Some(check))
        }
        None => (None, None),
    };

    Ok(StatusReport {
        schema_version: "af-qa-node-status/1".to_string(),
        configured: public_cfg.is_some(),
        config_path: config_path.display().to_string(),
        config: public_cfg,
        devices,
        hygiene,
        desk_health,
    })
}

pub struct QaNodeRunner {
    config: NodeConfig,
    transport: Arc<dyn QaNodeTransport>,
    probe: Arc<dyn DeviceProbe>,
    executor: Arc<dyn QaExecutor>,
    journal: JobJournal,
    options: RunOptions,
}

impl QaNodeRunner {
    pub fn new(
        config: NodeConfig,
        probe: Arc<dyn DeviceProbe>,
        executor: Arc<dyn QaExecutor>,
        options: RunOptions,
    ) -> Result<Self, RunnerError> {
        let client = QaNodeClient::new(&config.url, Some(config.bearer_token.clone()))?;
        let transport: Arc<dyn QaNodeTransport> = Arc::new(HttpTailscaleTransport::new(client));
        Self::with_transport(config, transport, probe, executor, options)
    }

    pub fn with_transport(
        config: NodeConfig,
        transport: Arc<dyn QaNodeTransport>,
        probe: Arc<dyn DeviceProbe>,
        executor: Arc<dyn QaExecutor>,
        options: RunOptions,
    ) -> Result<Self, RunnerError> {
        let journal = JobJournal::new(options.journal_dir.clone());
        Ok(Self {
            config,
            transport,
            probe,
            executor,
            journal,
            options,
        })
    }

    pub fn with_coordinator_transport(
        config: NodeConfig,
        coordinator_host_id: &str,
        transport: Arc<dyn QaNodeTransport>,
        probe: Arc<dyn DeviceProbe>,
        executor: Arc<dyn QaExecutor>,
        options: RunOptions,
    ) -> Result<Self, RunnerError> {
        if transport.kind() == TransportKind::EncryptedRemote && config.project_ids.is_empty() {
            return Err(RunnerError::Config(ConfigError::InvalidConfig(
                "encrypted-remote runner requires explicit non-empty project_ids".to_string(),
            )));
        }
        let journal = JobJournal::for_coordinator(&options.journal_dir, coordinator_host_id)?;
        Ok(Self {
            config,
            transport,
            probe,
            executor,
            journal,
            options,
        })
    }

    pub fn transport_kind(&self) -> TransportKind {
        self.transport.kind()
    }

    pub fn journal_dir(&self) -> &Path {
        self.journal.dir()
    }

    pub async fn recover_stale_journals(&self) -> Result<usize, RunnerError> {
        Ok(self.recover_stale_journals_detailed().await?.recovered)
    }

    async fn recover_stale_journals_detailed(&self) -> Result<RecoverySummary, RunnerError> {
        let entries = self.journal.list_entries()?;
        let mut recovered = 0usize;
        let mut unreaped_platforms = BTreeSet::new();
        for entry in entries {
            match entry.state.clone() {
                JournalState::Reserved { lease_id } => {
                    let _ = self
                        .transport
                        .release(
                            &entry.request_id,
                            &entry.platform,
                            entry.attempt,
                            &lease_id,
                            &self.config.node_id,
                        )
                        .await;
                    let completed = entry.with_completed(lease_id, "released_on_recovery");
                    self.journal.update_atomic(&completed)?;
                    recovered += 1;
                }
                JournalState::Starting { lease_id } => {
                    if self
                        .journal_interrupted_report(&entry, lease_id)
                        .await?
                        .closes_journal()
                    {
                        recovered += 1;
                    }
                }
                JournalState::Gated { lease_id, process } => {
                    if let Some(ref ident) = process
                        && !reap_verified_process_group_async(ident, RECOVERY_REAP_GRACE)
                            .await
                            .is_gone()
                    {
                        unreaped_platforms.insert(entry.platform.clone());
                        continue;
                    }
                    match self
                        .check_gate_lease_once(
                            &entry.request_id,
                            &entry.platform,
                            entry.attempt,
                            &lease_id,
                            gate_lease_check_budget(self.options.lease_ttl_ms),
                        )
                        .await
                    {
                        GateCheck::Open => {
                            if self
                                .journal_interrupted_report(&entry, lease_id)
                                .await?
                                .closes_journal()
                            {
                                recovered += 1;
                            }
                        }
                        GateCheck::CancelRequested => {
                            if self.finish_cancel(&entry, &lease_id).await? {
                                recovered += 1;
                            }
                        }
                        GateCheck::LeaseLost => {
                            let closed = entry.with_completed(lease_id, "lease_lost");
                            self.journal.update_atomic(&closed)?;
                            recovered += 1;
                        }
                        GateCheck::Unconfirmed => {}
                    }
                }
                JournalState::Started { lease_id, process } => {
                    if let Some(ref ident) = process
                        && !reap_verified_process_group_async(ident, RECOVERY_REAP_GRACE)
                            .await
                            .is_gone()
                    {
                        unreaped_platforms.insert(entry.platform.clone());
                        continue;
                    }
                    if self
                        .journal_interrupted_report(&entry, lease_id)
                        .await?
                        .closes_journal()
                    {
                        recovered += 1;
                    }
                }
                JournalState::Reporting {
                    lease_id,
                    body,
                    result_sha256,
                    client_error_retries,
                } => {
                    if self
                        .resend_journaled_report(
                            &entry,
                            lease_id,
                            &body,
                            &result_sha256,
                            client_error_retries,
                        )
                        .await?
                        .closes_journal()
                    {
                        recovered += 1;
                    }
                }
                JournalState::CancelAcking { lease_id } => {
                    if self.finish_cancel(&entry, &lease_id).await? {
                        recovered += 1;
                    }
                }
                JournalState::Completed { .. } => {}
            }
        }
        Ok(RecoverySummary {
            recovered,
            unreaped_platforms,
        })
    }

    async fn journal_interrupted_report(
        &self,
        entry: &JournalEntry,
        lease_id: String,
    ) -> Result<ReportDelivery, RunnerError> {
        let report = build_interrupted_report(&lease_id, &self.config.node_id);
        let result_sha = report.result_sha256.clone().unwrap_or_default();
        let reporting = entry.with_reporting(lease_id.clone(), report.clone(), result_sha.clone());
        self.journal.update_atomic(&reporting)?;
        self.resend_journaled_report(&reporting, lease_id, &report, &result_sha, 0)
            .await
    }

    async fn resend_journaled_report(
        &self,
        entry: &JournalEntry,
        lease_id: String,
        body: &ReportAttemptRequest,
        result_sha256: &str,
        client_error_retries: u32,
    ) -> Result<ReportDelivery, RunnerError> {
        let (delivery, outcome) = match self
            .transport
            .report(&entry.request_id, &entry.platform, entry.attempt, body)
            .await
        {
            Ok(_) => (ReportDelivery::Accepted, "reported"),
            Err(err) if is_stale_lease_cancel_requested(&err) => {
                return Ok(if self.finish_cancel(entry, &lease_id).await? {
                    ReportDelivery::TerminalRejected
                } else {
                    ReportDelivery::Pending
                });
            }
            Err(err) if is_terminal_report_conflict(&err) => {
                (ReportDelivery::TerminalRejected, "report_terminal")
            }
            Err(err @ (ClientError::Unauthorized { .. } | ClientError::Forbidden { .. }))
                if self.transport_kind() == TransportKind::EncryptedRemote =>
            {
                return Err(err.into());
            }
            Err(err) if is_bounded_report_client_error(&err) => {
                let next_retries = client_error_retries.saturating_add(1);
                if next_retries >= RECOVERY_REPORT_4XX_MAX_ATTEMPTS {
                    (ReportDelivery::ClientErrorExhausted, "report_rejected_4xx")
                } else {
                    let updated = entry.with_reporting_retry(
                        lease_id,
                        body.clone(),
                        result_sha256.to_string(),
                        next_retries,
                    );
                    self.journal.update_atomic(&updated)?;
                    return Ok(ReportDelivery::Pending);
                }
            }
            Err(_) => return Ok(ReportDelivery::Pending),
        };
        let completed = entry.with_completed(lease_id, outcome);
        self.journal.update_atomic(&completed)?;
        Ok(delivery)
    }

    async fn finish_cancel(
        &self,
        entry: &JournalEntry,
        lease_id: &str,
    ) -> Result<bool, RunnerError> {
        let acking = entry.with_cancel_acking(lease_id.to_string());
        self.journal.update_atomic(&acking)?;
        let ack = self
            .transport
            .cancel_ack(
                &entry.request_id,
                &entry.platform,
                entry.attempt,
                lease_id,
                &self.config.node_id,
            )
            .await;
        if !is_settled_cancel_ack(&ack) {
            return Ok(false);
        }
        let completed = acking.with_completed(lease_id.to_string(), "cancelled");
        self.journal.update_atomic(&completed)?;
        Ok(true)
    }

    pub async fn run_once(&self) -> Result<RunOnceOutcome, RunnerError> {
        if self.options.enforce_hygiene {
            let hygiene = self.probe.probe_hygiene().await;
            if !hygiene.clean {
                return Ok(RunOnceOutcome::HygieneBlocked {
                    findings: hygiene.findings,
                });
            }
        }

        let recovery = self.recover_stale_journals_detailed().await?;

        let probe_result = self.probe.probe_devices().await;
        let effective_platforms: Vec<String> = self
            .resolve_effective_platforms(&probe_result)
            .into_iter()
            .filter(|platform| !recovery.unreaped_platforms.contains(platform))
            .collect();

        let reg_req = RegisterNodeRequest {
            node_id: self.config.node_id.clone(),
            label: self.config.device_name.clone(),
            platforms: effective_platforms.clone(),
            project_ids: self.config.project_ids.clone(),
            simulators: probe_result.all_devices(),
        };
        let _ = self.transport.register(&reg_req).await?;

        if effective_platforms.is_empty() {
            return Ok(RunOnceOutcome::Idle);
        }

        let claim_req = ClaimJobRequest {
            node_id: self.config.node_id.clone(),
            platforms: effective_platforms,
            project_ids: self.config.project_ids.clone(),
            lease_ttl_ms: self.options.lease_ttl_ms,
        };
        let Some(job) = self.transport.claim(&claim_req).await? else {
            return Ok(RunOnceOutcome::Idle);
        };

        self.execute_claimed_job(job, &probe_result).await
    }

    pub async fn run_loop(&self) -> Result<(), RunnerError> {
        loop {
            let outcome = match self.run_once().await {
                Err(RunnerError::Client(ref err))
                    if !self.options.once
                        && self.transport_kind() == TransportKind::EncryptedRemote
                        && is_transient_error(err) =>
                {
                    RunOnceOutcome::Idle
                }
                result => result?,
            };
            if let RunOnceOutcome::HygieneBlocked { findings } = outcome {
                return Err(RunnerError::HygieneBlocked(findings.len()));
            }
            if self.options.once {
                return Ok(());
            }
            if matches!(
                outcome,
                RunOnceOutcome::Idle | RunOnceOutcome::SkippedAlreadyReserved { .. }
            ) {
                tokio::select! {
                    _ = tokio::time::sleep(self.options.poll_interval) => {}
                    _ = tokio::signal::ctrl_c() => return Ok(()),
                }
            }
        }
    }

    fn resolve_effective_platforms(&self, probe_result: &DeviceProbeResult) -> Vec<String> {
        let probed = probe_result.available_platforms();
        if probed.is_empty() {
            return Vec::new();
        }
        if self.config.platforms.is_empty() {
            return probed;
        }
        self.config
            .platforms
            .iter()
            .filter(|p| probed.contains(p))
            .cloned()
            .collect()
    }

    async fn send_started_with_retry(
        &self,
        job: &ClaimedJob,
        device_id: &str,
    ) -> Result<LeaseActionResponse, ClientError> {
        let mut last_err = None;
        for attempt_idx in 0..STARTED_RETRY_ATTEMPTS {
            match self
                .transport
                .started(
                    job,
                    &self.config.node_id,
                    device_id,
                    self.options.lease_ttl_ms,
                )
                .await
            {
                Ok(resp) => return Ok(resp),
                Err(err)
                    if is_transient_error(&err) && attempt_idx + 1 < STARTED_RETRY_ATTEMPTS =>
                {
                    last_err = Some(err);
                    tokio::time::sleep(STARTED_RETRY_BACKOFF).await;
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_err
            .unwrap_or_else(|| ClientError::Transport("started failed after retries".to_string())))
    }

    async fn check_gate_lease_once(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        lease_id: &str,
        attempt_timeout: Duration,
    ) -> GateCheck {
        match tokio::time::timeout(
            attempt_timeout,
            self.transport.heartbeat(
                request_id,
                platform,
                attempt,
                lease_id,
                &self.config.node_id,
                self.options.lease_ttl_ms,
            ),
        )
        .await
        {
            Ok(Ok(hb)) if hb.should_cancel() => GateCheck::CancelRequested,
            Ok(Ok(hb)) if hb.confirms_running_lease() => GateCheck::Open,
            Ok(Ok(_)) => GateCheck::Unconfirmed,
            Ok(Err(ClientError::HttpStatus {
                status: 409,
                ref code,
                ..
            })) if code == "attempt_cancelled" => GateCheck::CancelRequested,
            Ok(Err(ref err)) if is_stale_lease_cancel_requested(err) => GateCheck::CancelRequested,
            Ok(Err(ref err)) if is_lease_abort_error(err) => GateCheck::LeaseLost,
            Ok(Err(_)) | Err(_) => GateCheck::Unconfirmed,
        }
    }

    async fn confirm_lease_before_gate(&self, job: &ClaimedJob) -> GateCheck {
        let budget = gate_lease_check_budget(self.options.lease_ttl_ms);
        let deadline = tokio::time::Instant::now() + budget;
        for attempt in 0..GATE_LEASE_CHECK_ATTEMPTS {
            if attempt > 0 {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let backoff = GATE_LEASE_CHECK_BACKOFF.min(remaining / 2);
                if !backoff.is_zero() {
                    tokio::time::sleep(backoff).await;
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let attempts_left = (GATE_LEASE_CHECK_ATTEMPTS - attempt) as u32;
            let attempt_timeout = (remaining / attempts_left)
                .max(Duration::from_millis(1))
                .min(remaining);
            match self
                .check_gate_lease_once(
                    &job.request_id,
                    &job.platform,
                    job.attempt,
                    &job.lease_id,
                    attempt_timeout,
                )
                .await
            {
                GateCheck::Unconfirmed => {}
                decided => return decided,
            }
        }
        GateCheck::Unconfirmed
    }

    async fn execute_claimed_job(
        &self,
        job: ClaimedJob,
        probe_result: &DeviceProbeResult,
    ) -> Result<RunOnceOutcome, RunnerError> {
        if !self.config.project_ids.is_empty() && !self.config.project_ids.contains(&job.project_id)
        {
            let _ = self
                .transport
                .release(
                    &job.request_id,
                    &job.platform,
                    job.attempt,
                    &job.lease_id,
                    &self.config.node_id,
                )
                .await;
            return Err(RunnerError::Client(ClientError::Forbidden {
                code: "project_scope_denied".to_string(),
                message: "claimed job projectId is outside configured project_ids".to_string(),
            }));
        }
        let selected_device = probe_result
            .first_device_for(&job.platform)
            .ok_or_else(|| ClientError::InvalidResponse("No device for claimed platform".into()))?;
        let app_qa_run_id = format_app_qa_run_id(&job.request_id, &job.platform, job.attempt);
        let reserved_entry = JournalEntry::new_reserved(
            job.request_id.clone(),
            job.platform.clone(),
            job.attempt,
            app_qa_run_id.clone(),
            job.lease_id.clone(),
        );

        match self.journal.reserve_exclusive(&reserved_entry) {
            Ok(_) => {}
            Err(JournalError::AlreadyReserved) => {
                let _ = self
                    .transport
                    .release(
                        &job.request_id,
                        &job.platform,
                        job.attempt,
                        &job.lease_id,
                        &self.config.node_id,
                    )
                    .await;
                return Ok(RunOnceOutcome::SkippedAlreadyReserved {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                });
            }
            Err(err) => {
                let _ = self
                    .transport
                    .release(
                        &job.request_id,
                        &job.platform,
                        job.attempt,
                        &job.lease_id,
                        &self.config.node_id,
                    )
                    .await;
                return Err(RunnerError::Journal(err));
            }
        }

        let start_resp = match self
            .send_started_with_retry(&job, &selected_device.id)
            .await
        {
            Ok(resp) => resp,
            Err(err) if is_lease_abort_error(&err) => {
                self.finish_cancel(&reserved_entry, &job.lease_id).await?;
                return Ok(RunOnceOutcome::Cancelled {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                    lease_id: job.lease_id,
                });
            }
            Err(err) => {
                let completed =
                    reserved_entry.with_completed(job.lease_id.clone(), "start_rejected");
                let _ = self.journal.update_atomic(&completed);
                return Err(RunnerError::Client(err));
            }
        };

        if start_resp.should_cancel() {
            self.finish_cancel(&reserved_entry, &job.lease_id).await?;
            return Ok(RunOnceOutcome::Cancelled {
                request_id: job.request_id,
                platform: job.platform,
                attempt: job.attempt,
                lease_id: job.lease_id,
            });
        }

        let starting_entry = reserved_entry.with_starting(job.lease_id.clone());
        self.journal.update_atomic(&starting_entry)?;

        let run_dir = self.options.work_dir.join(&app_qa_run_id);
        let result_json_path = run_dir.join("summary.json");
        let job_ctx = QaJobContext {
            request_id: job.request_id.clone(),
            project_id: job.project_id.clone(),
            af_run: job.af_run.clone(),
            platform: job.platform.clone(),
            attempt: job.attempt,
            lease_id: job.lease_id.clone(),
            commit_sha: job.commit_sha.clone(),
            suite_id: job.suite_id.clone(),
            suite_version: job.suite_version.clone(),
            app_qa_run_id: app_qa_run_id.clone(),
            device_id: selected_device.id.clone(),
            device_name: selected_device.name.clone(),
            os_version: selected_device.os_version.clone(),
            required_test_ids: job.required_test_ids.clone(),
            expected_artifact_sha256: job.expected_artifact_sha256.clone(),
            result_json_path,
        };

        let mut handle = self.executor.start(job_ctx);
        let process = handle.wait_ready().await;
        let gated_entry = starting_entry.with_gated(job.lease_id.clone(), process.clone());
        if let Err(err) = self.journal.update_atomic(&gated_entry) {
            handle.cancel().await;
            return Err(RunnerError::Journal(err));
        }
        let active_entry = match self.confirm_lease_before_gate(&job).await {
            GateCheck::Open => {
                let started_entry = gated_entry.with_started(job.lease_id.clone(), process);
                if let Err(err) = self.journal.update_atomic(&started_entry) {
                    handle.cancel().await;
                    return Err(RunnerError::Journal(err));
                }
                handle.release().await;
                started_entry
            }
            GateCheck::Unconfirmed => {
                handle.withhold("lease_check_unavailable");
                gated_entry
            }
            GateCheck::CancelRequested => {
                handle.cancel().await;
                self.finish_cancel(&gated_entry, &job.lease_id).await?;
                return Ok(RunOnceOutcome::Cancelled {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                    lease_id: job.lease_id,
                });
            }
            GateCheck::LeaseLost => {
                handle.cancel().await;
                let closed = gated_entry.with_completed(job.lease_id.clone(), "lease_lost");
                self.journal.update_atomic(&closed)?;
                return Ok(RunOnceOutcome::LeaseLost {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                    lease_id: job.lease_id,
                });
            }
        };

        let exec_hb_timeout = gate_lease_check_budget(self.options.lease_ttl_ms);
        let mut hb_interval = tokio::time::interval(self.options.heartbeat_interval);
        hb_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        hb_interval.tick().await;

        let exec_output: ExecutionOutput = loop {
            tokio::select! {
                output = &mut handle.result => {
                    break output;
                }
                _ = hb_interval.tick() => {
                    match tokio::time::timeout(
                        exec_hb_timeout,
                        self.transport.heartbeat(
                            &job.request_id,
                            &job.platform,
                            job.attempt,
                            &job.lease_id,
                            &self.config.node_id,
                            self.options.lease_ttl_ms,
                        ),
                    ).await {
                        Ok(Ok(hb)) if hb.should_cancel() => {
                            handle.cancel().await;
                            self.finish_cancel(&active_entry, &job.lease_id).await?;
                            return Ok(RunOnceOutcome::Cancelled {
                                request_id: job.request_id,
                                platform: job.platform,
                                attempt: job.attempt,
                                lease_id: job.lease_id,
                            });
                        }
                        Ok(Err(ref err)) if is_lease_abort_error(err) => {
                            handle.cancel().await;
                            self.finish_cancel(&active_entry, &job.lease_id).await?;
                            return Ok(RunOnceOutcome::Cancelled {
                                request_id: job.request_id,
                                platform: job.platform,
                                attempt: job.attempt,
                                lease_id: job.lease_id,
                            });
                        }
                        Ok(_) | Err(_) => {}
                    }
                }
            }
        };

        let mut uploaded_count = 0usize;
        for artifact in &exec_output.artifacts {
            match self
                .transport
                .upload_artifact(
                    &job.request_id,
                    &job.platform,
                    job.attempt,
                    &artifact.rel_path,
                    &artifact.content_type,
                    artifact.bytes.clone(),
                )
                .await
            {
                Ok(_) => {
                    uploaded_count += 1;
                }
                Err(err) => {
                    let failure = classify_artifact_error(&artifact.rel_path, &err);
                    let mut blocked_report = ReportAttemptRequest {
                        lease_id: job.lease_id.clone(),
                        node_id: self.config.node_id.clone(),
                        af_run: Some(job.af_run.clone()),
                        verdict: QaVerdict::Blocked.as_str().to_string(),
                        code: Some(failure.code.clone()),
                        reason_code: Some(failure.code.clone()),
                        built_commit_sha: exec_output.built_commit_sha.clone(),
                        checkout_sha: exec_output.checkout_sha.clone(),
                        artifact_sha256: exec_output.artifact_sha256.clone(),
                        installed_sha256: exec_output.installed_sha256.clone(),
                        app_qa_run_id: exec_output.app_qa_run_id.clone(),
                        device_id: exec_output.device_id.clone(),
                        device_name: exec_output.device_name.clone(),
                        os_version: exec_output.os_version.clone(),
                        devices: exec_output.devices.clone(),
                        required_test_ids: exec_output.required_test_ids.clone(),
                        tests: exec_output.tests.clone(),
                        failed_step: Some(format!("artifact_upload:{}", failure.artifact_id)),
                        result_sha256: None,
                    };
                    let result_sha = compute_report_sha256(&blocked_report);
                    blocked_report.result_sha256 = Some(result_sha.clone());
                    let reporting_entry = active_entry.with_reporting(
                        job.lease_id.clone(),
                        blocked_report.clone(),
                        result_sha.clone(),
                    );
                    self.journal.update_atomic(&reporting_entry)?;
                    let reported_blocked = match self
                        .transport
                        .report(&job.request_id, &job.platform, job.attempt, &blocked_report)
                        .await
                    {
                        Ok(_) => {
                            let completed = reporting_entry
                                .with_completed(job.lease_id.clone(), "artifact_upload_failed");
                            self.journal.update_atomic(&completed)?;
                            true
                        }
                        Err(err) if is_stale_lease_cancel_requested(&err) => {
                            self.finish_cancel(&reporting_entry, &job.lease_id).await?;
                            return Ok(RunOnceOutcome::Cancelled {
                                request_id: job.request_id,
                                platform: job.platform,
                                attempt: job.attempt,
                                lease_id: job.lease_id,
                            });
                        }
                        Err(err) if is_terminal_report_conflict(&err) => {
                            let completed = reporting_entry
                                .with_completed(job.lease_id.clone(), "report_terminal");
                            self.journal.update_atomic(&completed)?;
                            false
                        }
                        Err(err) if is_bounded_report_client_error(&err) => {
                            let updated = reporting_entry.with_reporting_retry(
                                job.lease_id.clone(),
                                blocked_report,
                                result_sha,
                                1,
                            );
                            let _ = self.journal.update_atomic(&updated);
                            false
                        }
                        Err(_) => false,
                    };
                    return Ok(RunOnceOutcome::ArtifactUploadFailed {
                        request_id: job.request_id,
                        platform: job.platform,
                        attempt: job.attempt,
                        lease_id: job.lease_id,
                        failure,
                        reported_blocked,
                    });
                }
            }
        }

        let mut report_req = ReportAttemptRequest {
            lease_id: job.lease_id.clone(),
            node_id: self.config.node_id.clone(),
            af_run: Some(job.af_run.clone()),
            verdict: exec_output.verdict.as_str().to_string(),
            code: exec_output.code.clone(),
            reason_code: exec_output.code.clone(),
            built_commit_sha: exec_output.built_commit_sha.clone(),
            checkout_sha: exec_output.checkout_sha.clone(),
            artifact_sha256: exec_output.artifact_sha256.clone(),
            installed_sha256: exec_output.installed_sha256.clone(),
            app_qa_run_id: exec_output.app_qa_run_id.clone(),
            device_id: exec_output.device_id.clone(),
            device_name: exec_output.device_name.clone(),
            os_version: exec_output.os_version.clone(),
            devices: exec_output.devices.clone(),
            required_test_ids: exec_output.required_test_ids.clone(),
            tests: exec_output.tests.clone(),
            failed_step: exec_output.failed_step.clone(),
            result_sha256: None,
        };
        let result_sha = compute_report_sha256(&report_req);
        report_req.result_sha256 = Some(result_sha.clone());
        let reporting_entry = active_entry.with_reporting(
            job.lease_id.clone(),
            report_req.clone(),
            result_sha.clone(),
        );
        self.journal.update_atomic(&reporting_entry)?;

        match self
            .transport
            .report(&job.request_id, &job.platform, job.attempt, &report_req)
            .await
        {
            Ok(response) => {
                let verdict = response["verdict"].as_str().ok_or_else(|| {
                    RunnerError::Client(ClientError::InvalidResponse(
                        "QA report response is missing its verdict".to_string(),
                    ))
                })?;
                let completed = reporting_entry.with_completed(job.lease_id.clone(), "reported");
                self.journal.update_atomic(&completed)?;
                Ok(RunOnceOutcome::Reported {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                    lease_id: job.lease_id,
                    verdict: verdict.to_string(),
                    artifacts_uploaded: uploaded_count,
                })
            }
            Err(err) if is_stale_lease_cancel_requested(&err) => {
                self.finish_cancel(&reporting_entry, &job.lease_id).await?;
                Ok(RunOnceOutcome::Cancelled {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                    lease_id: job.lease_id,
                })
            }
            Err(err) if is_terminal_report_conflict(&err) => {
                let completed =
                    reporting_entry.with_completed(job.lease_id.clone(), "report_terminal");
                self.journal.update_atomic(&completed)?;
                Ok(RunOnceOutcome::Cancelled {
                    request_id: job.request_id,
                    platform: job.platform,
                    attempt: job.attempt,
                    lease_id: job.lease_id,
                })
            }
            Err(err) => {
                if is_bounded_report_client_error(&err) {
                    let updated = reporting_entry.with_reporting_retry(
                        job.lease_id.clone(),
                        report_req,
                        result_sha,
                        1,
                    );
                    let _ = self.journal.update_atomic(&updated);
                }
                Err(RunnerError::Client(err))
            }
        }
    }
}

fn build_interrupted_report(lease_id: &str, node_id: &str) -> ReportAttemptRequest {
    let mut req = ReportAttemptRequest {
        lease_id: lease_id.to_string(),
        node_id: node_id.to_string(),
        af_run: None,
        verdict: QaVerdict::Blocked.as_str().to_string(),
        code: Some("interrupted".to_string()),
        reason_code: Some("interrupted".to_string()),
        built_commit_sha: None,
        checkout_sha: None,
        artifact_sha256: None,
        installed_sha256: None,
        app_qa_run_id: None,
        device_id: None,
        device_name: None,
        os_version: None,
        devices: Vec::new(),
        required_test_ids: Vec::new(),
        tests: Vec::new(),
        failed_step: Some("recovered_interrupted_attempt".to_string()),
        result_sha256: None,
    };
    req.result_sha256 = Some(compute_report_sha256(&req));
    req
}

fn compute_report_sha256(req: &ReportAttemptRequest) -> String {
    let bytes = serde_json::to_vec(req).unwrap_or_default();
    af_redact::sha256_hex(&bytes)
}

fn is_settled_cancel_ack(ack: &Result<serde_json::Value, ClientError>) -> bool {
    match ack {
        Ok(_) => true,
        Err(ClientError::HttpStatus { status: 409, .. }) => true,
        Err(_) => false,
    }
}

fn is_lease_abort_error(err: &ClientError) -> bool {
    match err {
        ClientError::HttpStatus {
            status: 409, code, ..
        } => matches!(code.as_str(), "stale_lease" | "attempt_cancelled"),
        ClientError::Unauthorized { .. } | ClientError::Forbidden { .. } => true,
        _ => false,
    }
}

fn is_stale_lease_cancel_requested(err: &ClientError) -> bool {
    matches!(
        err,
        ClientError::HttpStatus {
            status: 409,
            code,
            cancel_requested: true,
            ..
        } if code == "stale_lease"
    )
}

fn is_terminal_report_conflict(err: &ClientError) -> bool {
    matches!(
        err,
        ClientError::HttpStatus { status: 409, code, .. }
            if matches!(
                code.as_str(),
                "attempt_cancelled"
                    | "stale_lease"
                    | "result_conflict"
                    | "qa_request_not_active"
            )
    )
}

fn is_bounded_report_client_error(err: &ClientError) -> bool {
    if is_terminal_report_conflict(err) {
        return false;
    }
    match err {
        ClientError::HttpStatus { status, .. } => {
            (400..500).contains(status) && !matches!(*status, 408 | 429)
        }
        ClientError::Unauthorized { .. }
        | ClientError::Forbidden { .. }
        | ClientError::InvalidParameter(_) => true,
        _ => false,
    }
}

fn is_transient_error(err: &ClientError) -> bool {
    match err {
        ClientError::Transport(_) => true,
        ClientError::HttpStatus { status, .. } => *status >= 500 || *status == 429,
        _ => false,
    }
}

fn classify_artifact_error(rel_path: &str, err: &ClientError) -> ArtifactUploadFailure {
    match err {
        ClientError::ArtifactStorageFull {
            artifact_id,
            code,
            message,
        } => ArtifactUploadFailure {
            artifact_id: artifact_id.clone(),
            status_code: 507,
            code: code.clone(),
            message: message.clone(),
        },
        ClientError::ArtifactConflict {
            artifact_id,
            code,
            message,
        } => ArtifactUploadFailure {
            artifact_id: artifact_id.clone(),
            status_code: 409,
            code: code.clone(),
            message: message.clone(),
        },
        ClientError::ArtifactDigestMismatch {
            artifact_id,
            expected,
            actual,
        } => ArtifactUploadFailure {
            artifact_id: artifact_id.clone(),
            status_code: 502,
            code: "artifact_digest_mismatch".to_string(),
            message: format!("sha256 mismatch: expected {expected}, got {actual}"),
        },
        ClientError::HttpStatus {
            status,
            code,
            message,
            ..
        } => ArtifactUploadFailure {
            artifact_id: rel_path.to_string(),
            status_code: *status,
            code: code.clone(),
            message: message.clone(),
        },
        other => ArtifactUploadFailure {
            artifact_id: rel_path.to_string(),
            status_code: 0,
            code: "artifact_upload_error".to_string(),
            message: other.to_string(),
        },
    }
}

pub fn run_once_exit_code(outcome: &RunOnceOutcome) -> u8 {
    match outcome {
        RunOnceOutcome::HygieneBlocked { .. } => 3,
        RunOnceOutcome::ArtifactUploadFailed { .. } => 6,
        RunOnceOutcome::LeaseLost { .. } => 7,
        _ => 0,
    }
}
