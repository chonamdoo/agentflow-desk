use std::fmt;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use desk_protocol::{
    DeskClient, DeskError, DeviceExchangeRequest, HostMode, SessionGate, SshSessionIssueOutput,
};

use crate::backend::BackendMsg;
use crate::cli::Args;

const LOCAL_FALLBACK_PREVENTED_NOTICE: &str = "로컬 서버를 대신 띄우지 않았습니다. 띄웠다면 이 Mac의 작업 기록을 원격 서버 기록으로 착각할 수 있습니다.";

#[derive(Debug, Clone)]
pub struct RemoteAttachOptions {
    pub destination: String,
    pub ssh_key: Option<PathBuf>,
    pub remote_attach_port: u16,
    pub ssh_bin: PathBuf,
    pub device_label: String,
    pub health_timeout: Duration,
    #[cfg(test)]
    pub revoke_on_exit: bool,
}

impl RemoteAttachOptions {
    pub fn from_args(args: &Args) -> Result<Self> {
        args.validate_mode()?;
        let destination = args
            .remote_ssh
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("remote_ssh destination is empty"))?
            .to_string();
        Ok(Self {
            destination,
            ssh_key: args.remote_ssh_key.clone(),
            remote_attach_port: args.remote_attach_port,
            ssh_bin: args.ssh_bin.clone(),
            device_label: default_device_label(),
            health_timeout: Duration::from_secs(10),
            #[cfg(test)]
            revoke_on_exit: true,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAttachStepState {
    Pending,
    Active,
    Done,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteAttachFailureStage {
    Destination,
    IssueCode,
    Forward,
    VerifyExchange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAttachFailure {
    pub destination: String,
    pub local_port: Option<u16>,
    pub remote_port: Option<u16>,
    pub stage: RemoteAttachFailureStage,
    pub reason: String,
}

impl fmt::Display for RemoteAttachFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.reason)
    }
}

impl std::error::Error for RemoteAttachFailure {}

impl RemoteAttachFailure {
    pub fn to_progress(&self) -> RemoteAttachProgress {
        RemoteAttachProgress::failed_at(
            self.stage,
            self.destination.clone(),
            self.local_port,
            self.remote_port,
            self.reason.clone(),
        )
    }

    pub fn from_message(
        destination: impl Into<String>,
        local_port: Option<u16>,
        remote_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        let reason = reason.into();
        let stage = classify_failure_stage(&reason);
        Self {
            destination: destination.into(),
            local_port,
            remote_port,
            stage,
            reason,
        }
    }
}

fn classify_failure_stage(reason: &str) -> RemoteAttachFailureStage {
    if reason.contains("1단계")
        || reason.contains("목적지")
        || reason.contains("attach 포트")
        || reason.contains("remote_ssh")
        || reason.contains("cannot be combined with --remote-ssh")
        || reason.contains("--remote-attach-port")
    {
        RemoteAttachFailureStage::Destination
    } else if reason.contains("2단계")
        || reason.contains("일회용 코드 발급")
        || reason.contains("ssh session issue")
    {
        RemoteAttachFailureStage::IssueCode
    } else if reason.contains("4단계")
        || reason.contains("instance mismatch")
        || reason.contains("서버 신원")
        || reason.contains("버전 불일치")
        || reason.contains("일회용 코드 교환")
    {
        RemoteAttachFailureStage::VerifyExchange
    } else {
        RemoteAttachFailureStage::Forward
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAttachProgress {
    pub destination: String,
    pub local_port: Option<u16>,
    pub remote_port: Option<u16>,
    pub step_destination: RemoteAttachStepState,
    pub step_issue_code: RemoteAttachStepState,
    pub step_forward: RemoteAttachStepState,
    pub step_verify_exchange: RemoteAttachStepState,
    pub fallback_prevented_notice: Option<String>,
}

impl RemoteAttachProgress {
    pub fn checking_destination(destination: impl Into<String>) -> Self {
        Self {
            destination: destination.into(),
            local_port: None,
            remote_port: None,
            step_destination: RemoteAttachStepState::Active,
            step_issue_code: RemoteAttachStepState::Pending,
            step_forward: RemoteAttachStepState::Pending,
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: None,
        }
    }

    pub fn connecting(destination: impl Into<String>) -> Self {
        Self {
            destination: destination.into(),
            local_port: None,
            remote_port: None,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Active,
            step_forward: RemoteAttachStepState::Pending,
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: None,
        }
    }

    pub fn forwarding(
        destination: impl Into<String>,
        local_port: Option<u16>,
        remote_port: Option<u16>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port,
            remote_port,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Done,
            step_forward: RemoteAttachStepState::Active,
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: None,
        }
    }

    pub fn verifying_exchange(
        destination: impl Into<String>,
        local_port: u16,
        remote_port: Option<u16>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port: Some(local_port),
            remote_port,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Done,
            step_forward: RemoteAttachStepState::Done,
            step_verify_exchange: RemoteAttachStepState::Active,
            fallback_prevented_notice: None,
        }
    }

    pub fn connected(
        destination: impl Into<String>,
        local_port: u16,
        remote_port: Option<u16>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port: Some(local_port),
            remote_port,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Done,
            step_forward: RemoteAttachStepState::Done,
            step_verify_exchange: RemoteAttachStepState::Done,
            fallback_prevented_notice: None,
        }
    }

    pub fn destination_failed(
        destination: impl Into<String>,
        remote_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port: None,
            remote_port,
            step_destination: RemoteAttachStepState::Failed(reason.into()),
            step_issue_code: RemoteAttachStepState::Pending,
            step_forward: RemoteAttachStepState::Pending,
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: Some(LOCAL_FALLBACK_PREVENTED_NOTICE.to_string()),
        }
    }

    pub fn issue_code_failed(
        destination: impl Into<String>,
        remote_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port: None,
            remote_port,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Failed(reason.into()),
            step_forward: RemoteAttachStepState::Pending,
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: Some(LOCAL_FALLBACK_PREVENTED_NOTICE.to_string()),
        }
    }

    pub fn forward_failed(
        destination: impl Into<String>,
        local_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port,
            remote_port: None,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Done,
            step_forward: RemoteAttachStepState::Failed(reason.into()),
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: Some(LOCAL_FALLBACK_PREVENTED_NOTICE.to_string()),
        }
    }

    pub fn verify_exchange_failed(
        destination: impl Into<String>,
        local_port: Option<u16>,
        remote_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port,
            remote_port,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Done,
            step_forward: RemoteAttachStepState::Done,
            step_verify_exchange: RemoteAttachStepState::Failed(reason.into()),
            fallback_prevented_notice: Some(LOCAL_FALLBACK_PREVENTED_NOTICE.to_string()),
        }
    }

    pub fn failed_at(
        stage: RemoteAttachFailureStage,
        destination: impl Into<String>,
        local_port: Option<u16>,
        remote_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        match stage {
            RemoteAttachFailureStage::Destination => {
                Self::destination_failed(destination, remote_port, reason)
            }
            RemoteAttachFailureStage::IssueCode => {
                Self::issue_code_failed(destination, remote_port, reason)
            }
            RemoteAttachFailureStage::Forward => {
                Self::forward_failed(destination, local_port, reason).with_remote_port(remote_port)
            }
            RemoteAttachFailureStage::VerifyExchange => {
                Self::verify_exchange_failed(destination, local_port, remote_port, reason)
            }
        }
    }

    pub fn with_remote_port(mut self, remote_port: Option<u16>) -> Self {
        self.remote_port = remote_port;
        self
    }

    pub fn failed_stage(&self) -> Option<RemoteAttachFailureStage> {
        if matches!(self.step_destination, RemoteAttachStepState::Failed(_)) {
            Some(RemoteAttachFailureStage::Destination)
        } else if matches!(self.step_issue_code, RemoteAttachStepState::Failed(_)) {
            Some(RemoteAttachFailureStage::IssueCode)
        } else if matches!(self.step_forward, RemoteAttachStepState::Failed(_)) {
            Some(RemoteAttachFailureStage::Forward)
        } else if matches!(self.step_verify_exchange, RemoteAttachStepState::Failed(_)) {
            Some(RemoteAttachFailureStage::VerifyExchange)
        } else {
            None
        }
    }

    pub fn stage_revision(&self) -> u64 {
        if self.failed_stage().is_some()
            || matches!(self.step_verify_exchange, RemoteAttachStepState::Done)
        {
            5
        } else if matches!(self.step_verify_exchange, RemoteAttachStepState::Active) {
            4
        } else if matches!(self.step_forward, RemoteAttachStepState::Active) {
            3
        } else if matches!(self.step_issue_code, RemoteAttachStepState::Active) {
            2
        } else {
            1
        }
    }
}

/// Ordered revision coordinate `(connection_epoch, resync_epoch, seq)` for monotonic state/status application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct RevisionStamp {
    pub connection_epoch: u64,
    pub resync_epoch: u64,
    pub seq: u64,
}

impl RevisionStamp {
    /// Creates a new revision coordinate.
    pub const fn new(connection_epoch: u64, resync_epoch: u64, seq: u64) -> Self {
        Self {
            connection_epoch,
            resync_epoch,
            seq,
        }
    }
}

/// Class A monotonic revision guard dropping stale lower-revision state and status responses.
#[derive(Debug, Clone, Default)]
pub struct MonotonicRevisionGuard {
    min_connection_epoch: u64,
    last_applied: Option<RevisionStamp>,
}

impl MonotonicRevisionGuard {
    /// Creates a new guard accepting initial state from any epoch.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a guard anchored to an initial connection epoch.
    pub fn with_connection_epoch(connection_epoch: u64) -> Self {
        Self {
            min_connection_epoch: connection_epoch,
            last_applied: None,
        }
    }

    /// Returns the most recently accepted revision coordinate.
    #[cfg(test)]
    pub fn last_applied(&self) -> Option<RevisionStamp> {
        self.last_applied
    }

    /// Advances the active connection epoch and clears prior epoch sequence state so a new server resets cleanly.
    pub fn reset_for_connection_epoch(&mut self, connection_epoch: u64) {
        if connection_epoch > self.min_connection_epoch {
            self.min_connection_epoch = connection_epoch;
        }
        if self
            .last_applied
            .is_some_and(|last| last.connection_epoch < self.min_connection_epoch)
        {
            self.last_applied = None;
        }
    }

    /// Advances the resync epoch within `connection_epoch` so earlier in-flight responses are superseded.
    pub fn advance_resync_epoch(&mut self, connection_epoch: u64, resync_epoch: u64) {
        self.accept_at_least(RevisionStamp::new(connection_epoch, resync_epoch, 0));
    }

    /// Accepts `incoming` if it belongs to the active epoch and does not regress `(connection_epoch, resync_epoch, seq)`.
    pub fn accept_at_least(&mut self, incoming: RevisionStamp) -> bool {
        self.accept_internal(incoming, false)
    }

    /// Accepts `incoming` only if it strictly advances beyond the last applied revision in the active epoch.
    pub fn accept_strict(&mut self, incoming: RevisionStamp) -> bool {
        self.accept_internal(incoming, true)
    }

    fn accept_internal(&mut self, incoming: RevisionStamp, strict: bool) -> bool {
        if incoming.connection_epoch < self.min_connection_epoch {
            return false;
        }
        let allowed = match self.last_applied {
            None => true,
            Some(last) if strict => incoming > last,
            Some(last) => incoming >= last,
        };
        if !allowed {
            return false;
        }
        self.min_connection_epoch = self.min_connection_epoch.max(incoming.connection_epoch);
        self.last_applied = Some(incoming);
        true
    }
}

pub enum StartupBootstrapOutcome<Local> {
    RemoteConnected(RemoteAttachedDesk),
    RemoteFailed(RemoteAttachFailure),
    Local(Local),
}

pub struct ManagedSshTunnel {
    child: Arc<Mutex<Option<Child>>>,
    gate: SessionGate,
}

impl ManagedSshTunnel {
    #[cfg(test)]
    pub(crate) fn from_gate_for_test(gate: SessionGate) -> Self {
        Self {
            child: Arc::new(Mutex::new(None)),
            gate,
        }
    }

    pub fn gate(&self) -> &SessionGate {
        &self.gate
    }

    pub fn shutdown(&mut self) {
        self.gate.revoke();
        let mut guard = self.child.lock().expect("ssh child lock");
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ManagedSshTunnel {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct RemoteAttachedDesk {
    pub client: DeskClient,
    pub tunnel: ManagedSshTunnel,
    pub destination: String,
    pub instance_id: String,
    pub local_port: u16,
    pub host_mode: Option<HostMode>,
}

pub fn resolve_startup_with_autostart<Local>(
    runtime: &tokio::runtime::Runtime,
    args: &Args,
    tunnel_exit_tx: Option<async_channel::Sender<BackendMsg>>,
    mut on_progress: impl FnMut(RemoteAttachProgress),
    local_autostart: impl FnOnce() -> Result<Local>,
) -> Result<StartupBootstrapOutcome<Local>> {
    if args.is_remote_mode() || args.remote_ssh.is_some() {
        let opts = match RemoteAttachOptions::from_args(args) {
            Ok(opts) => opts,
            Err(err) => {
                let destination = args.remote_ssh.clone().unwrap_or_default();
                let remote_port = (args.remote_attach_port != 0).then_some(args.remote_attach_port);
                let failure = RemoteAttachFailure {
                    destination,
                    local_port: None,
                    remote_port,
                    stage: RemoteAttachFailureStage::Destination,
                    reason: format!(
                        "1단계(목적지 확인) 실패 — 로컬 서버로 대체하지 않습니다: {err}"
                    ),
                };
                on_progress(failure.to_progress());
                return Ok(StartupBootstrapOutcome::RemoteFailed(failure));
            }
        };
        return match runtime.block_on(connect_remote_desk_with_progress(
            &opts,
            tunnel_exit_tx,
            on_progress,
        )) {
            Ok(attached) => Ok(StartupBootstrapOutcome::RemoteConnected(attached)),
            Err(failure) => Ok(StartupBootstrapOutcome::RemoteFailed(failure)),
        };
    }

    local_autostart().map(StartupBootstrapOutcome::Local)
}

pub async fn resolve_remote_or_local_with_autostart<Local, F, Fut>(
    args: &Args,
    tunnel_exit_tx: Option<async_channel::Sender<BackendMsg>>,
    mut on_progress: impl FnMut(RemoteAttachProgress),
    local_autostart: F,
) -> Result<StartupBootstrapOutcome<Local>>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Local>>,
{
    if args.is_remote_mode() || args.remote_ssh.is_some() {
        let opts = match RemoteAttachOptions::from_args(args) {
            Ok(opts) => opts,
            Err(err) => {
                let destination = args.remote_ssh.clone().unwrap_or_default();
                let remote_port = (args.remote_attach_port != 0).then_some(args.remote_attach_port);
                let failure = RemoteAttachFailure {
                    destination,
                    local_port: None,
                    remote_port,
                    stage: RemoteAttachFailureStage::Destination,
                    reason: format!(
                        "1단계(목적지 확인) 실패 — 로컬 서버로 대체하지 않습니다: {err}"
                    ),
                };
                on_progress(failure.to_progress());
                return Ok(StartupBootstrapOutcome::RemoteFailed(failure));
            }
        };
        return match connect_remote_desk_with_progress(&opts, tunnel_exit_tx, on_progress).await {
            Ok(attached) => Ok(StartupBootstrapOutcome::RemoteConnected(attached)),
            Err(failure) => Ok(StartupBootstrapOutcome::RemoteFailed(failure)),
        };
    }

    local_autostart().await.map(StartupBootstrapOutcome::Local)
}

pub async fn connect_remote_desk(
    opts: &RemoteAttachOptions,
    on_exit: Option<async_channel::Sender<BackendMsg>>,
) -> Result<RemoteAttachedDesk> {
    connect_remote_desk_with_progress(opts, on_exit, |_| {})
        .await
        .map_err(anyhow::Error::new)
}

pub async fn connect_remote_desk_with_progress(
    opts: &RemoteAttachOptions,
    on_exit: Option<async_channel::Sender<BackendMsg>>,
    mut on_progress: impl FnMut(RemoteAttachProgress),
) -> std::result::Result<RemoteAttachedDesk, RemoteAttachFailure> {
    let trimmed_dest = opts.destination.trim().to_string();
    let remote_port = (opts.remote_attach_port != 0).then_some(opts.remote_attach_port);
    on_progress(
        RemoteAttachProgress::checking_destination(&trimmed_dest).with_remote_port(remote_port),
    );

    if trimmed_dest.is_empty() {
        let reason = "1단계(목적지 확인) 실패: 원격 SSH 목적지가 비어 있습니다".to_string();
        let failure = RemoteAttachFailure {
            destination: trimmed_dest,
            local_port: None,
            remote_port,
            stage: RemoteAttachFailureStage::Destination,
            reason,
        };
        on_progress(failure.to_progress());
        return Err(failure);
    }
    if trimmed_dest.starts_with('-') {
        let reason = format!(
            "1단계(목적지 확인) 실패: 잘못된 원격 SSH 목적지 '{}'",
            trimmed_dest
        );
        let failure = RemoteAttachFailure {
            destination: trimmed_dest,
            local_port: None,
            remote_port,
            stage: RemoteAttachFailureStage::Destination,
            reason,
        };
        on_progress(failure.to_progress());
        return Err(failure);
    }
    if opts.remote_attach_port == 0 {
        let reason = "1단계(목적지 확인) 실패: 원격 attach 포트는 0일 수 없습니다".to_string();
        let failure = RemoteAttachFailure {
            destination: trimmed_dest,
            local_port: None,
            remote_port: None,
            stage: RemoteAttachFailureStage::Destination,
            reason,
        };
        on_progress(failure.to_progress());
        return Err(failure);
    }

    on_progress(RemoteAttachProgress::connecting(&trimmed_dest).with_remote_port(remote_port));
    let issued = match run_ssh_session_issue(opts).await {
        Ok(issued) => issued,
        Err(err) => {
            let reason =
                format!("2단계(일회용 코드 발급) 실패 — 로컬 서버로 대체하지 않습니다: {err}");
            let failure = RemoteAttachFailure {
                destination: trimmed_dest,
                local_port: None,
                remote_port,
                stage: RemoteAttachFailureStage::IssueCode,
                reason,
            };
            on_progress(failure.to_progress());
            return Err(failure);
        }
    };

    on_progress(RemoteAttachProgress::forwarding(
        &trimmed_dest,
        None,
        remote_port,
    ));
    let local_port = match reserve_ephemeral_loopback_port() {
        Ok(port) => port,
        Err(err) => {
            let reason =
                format!("3단계(SSH 포워드) 실패 — 로컬 서버를 대신 띄우지 않았습니다: {err}");
            let failure = RemoteAttachFailure {
                destination: trimmed_dest,
                local_port: None,
                remote_port,
                stage: RemoteAttachFailureStage::Forward,
                reason,
            };
            on_progress(failure.to_progress());
            return Err(failure);
        }
    };
    on_progress(RemoteAttachProgress::forwarding(
        &trimmed_dest,
        Some(local_port),
        remote_port,
    ));

    let mut tunnel = match spawn_ssh_forward_tunnel(opts, local_port) {
        Ok(tunnel) => tunnel,
        Err(err) => {
            let reason =
                format!("3단계(SSH 포워드) 실패 — 로컬 서버를 대신 띄우지 않았습니다: {err}");
            let failure = RemoteAttachFailure {
                destination: trimmed_dest,
                local_port: Some(local_port),
                remote_port,
                stage: RemoteAttachFailureStage::Forward,
                reason,
            };
            on_progress(failure.to_progress());
            return Err(failure);
        }
    };

    let base_url = format!("http://127.0.0.1:{local_port}");
    let health = match poll_tunnel_health(&base_url, &mut tunnel, opts.health_timeout).await {
        Ok(h) => h,
        Err(err) => {
            tunnel.shutdown();
            let reason = format!(
                "3단계(SSH 포워드 및 헬스 확인) 실패 — 로컬 서버를 대신 띄우지 않았습니다: {err}"
            );
            let failure = RemoteAttachFailure {
                destination: trimmed_dest,
                local_port: Some(local_port),
                remote_port,
                stage: RemoteAttachFailureStage::Forward,
                reason,
            };
            on_progress(failure.to_progress());
            return Err(failure);
        }
    };

    if !health.ok {
        tunnel.shutdown();
        let reason = "3단계(SSH 포워드 및 헬스 확인) 실패: 원격 서버가 정상 상태(ok=true)를 반환하지 않았습니다".to_string();
        let failure = RemoteAttachFailure {
            destination: trimmed_dest,
            local_port: Some(local_port),
            remote_port,
            stage: RemoteAttachFailureStage::Forward,
            reason,
        };
        on_progress(failure.to_progress());
        return Err(failure);
    }

    on_progress(RemoteAttachProgress::verifying_exchange(
        &trimmed_dest,
        local_port,
        remote_port,
    ));

    let actual_instance = health.instance_id.clone().unwrap_or_default();
    if actual_instance != issued.instance_id {
        tunnel.shutdown();
        let mismatch = DeskError::InstanceMismatch {
            expected: issued.instance_id,
            actual: actual_instance,
        };
        let reason = format!("4단계(서버 신원 확인) 실패: {mismatch}");
        let failure = RemoteAttachFailure {
            destination: trimmed_dest,
            local_port: Some(local_port),
            remote_port,
            stage: RemoteAttachFailureStage::VerifyExchange,
            reason,
        };
        on_progress(failure.to_progress());
        return Err(failure);
    }
    if health.version != issued.version {
        tunnel.shutdown();
        let reason = format!(
            "4단계(서버 신원 확인) 실패: 원격 서버 버전 불일치: 기대 '{}', 실제 '{}' — 코드를 전송하지 않았습니다",
            issued.version, health.version
        );
        let failure = RemoteAttachFailure {
            destination: trimmed_dest,
            local_port: Some(local_port),
            remote_port,
            stage: RemoteAttachFailureStage::VerifyExchange,
            reason,
        };
        on_progress(failure.to_progress());
        return Err(failure);
    }

    let exchange_req = DeviceExchangeRequest {
        code: issued.code,
        device_label: opts.device_label.clone(),
        instance_id: issued.instance_id.clone(),
    };
    let (config, exchange_res) =
        match DeskClient::exchange_device_code(&base_url, &base_url, &exchange_req).await {
            Ok(pair) => pair,
            Err(err) => {
                tunnel.shutdown();
                let reason = format!("4단계(일회용 코드 교환) 실패: {err}");
                let failure = RemoteAttachFailure {
                    destination: trimmed_dest,
                    local_port: Some(local_port),
                    remote_port,
                    stage: RemoteAttachFailureStage::VerifyExchange,
                    reason,
                };
                on_progress(failure.to_progress());
                return Err(failure);
            }
        };
    drop(exchange_req);

    let client = match DeskClient::new_with_gate(config, tunnel.gate().clone()) {
        Ok(client) => client,
        Err(err) => {
            tunnel.shutdown();
            let reason = format!("4단계(일회용 코드 교환) 실패: {err}");
            let failure = RemoteAttachFailure {
                destination: trimmed_dest,
                local_port: Some(local_port),
                remote_port,
                stage: RemoteAttachFailureStage::VerifyExchange,
                reason,
            };
            on_progress(failure.to_progress());
            return Err(failure);
        }
    };
    let host_mode = health.host_mode;

    #[cfg(test)]
    let revoke_on_exit = opts.revoke_on_exit;
    #[cfg(not(test))]
    let revoke_on_exit = true;

    spawn_ssh_exit_watcher(
        tunnel.child.clone(),
        tunnel.gate().clone(),
        revoke_on_exit,
        on_exit,
    );

    on_progress(RemoteAttachProgress::connected(
        &trimmed_dest,
        local_port,
        remote_port,
    ));

    Ok(RemoteAttachedDesk {
        client,
        tunnel,
        destination: trimmed_dest,
        instance_id: exchange_res.instance_id,
        local_port,
        host_mode,
    })
}

async fn run_ssh_session_issue(opts: &RemoteAttachOptions) -> Result<SshSessionIssueOutput> {
    let ssh_bin = opts.ssh_bin.clone();
    let ssh_key = opts.ssh_key.clone();
    let destination = opts.destination.clone();

    let output = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(&ssh_bin);
        if let Some(key) = &ssh_key {
            cmd.arg("-i").arg(key).arg("-o").arg("IdentitiesOnly=yes");
        }
        cmd.arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("ConnectTimeout=10")
            .arg(&destination)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.output()
    })
    .await
    .context("ssh session issue task join failed")?
    .with_context(|| format!("failed to execute {}", opts.ssh_bin.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "ssh session issue failed (exit {:?}): {}",
            output.status.code(),
            stderr.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed = SshSessionIssueOutput::parse_from_stdout(&stdout)?;
    Ok(parsed)
}

fn reserve_ephemeral_loopback_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .context("failed to reserve ephemeral 127.0.0.1 port for SSH tunnel")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    if port == 0 {
        bail!("OS returned ephemeral port 0");
    }
    Ok(port)
}

fn spawn_ssh_forward_tunnel(
    opts: &RemoteAttachOptions,
    local_port: u16,
) -> Result<ManagedSshTunnel> {
    let mut cmd = Command::new(&opts.ssh_bin);
    cmd.arg("-N")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-o")
        .arg("ServerAliveInterval=5")
        .arg("-o")
        .arg("ServerAliveCountMax=3");
    if let Some(key) = &opts.ssh_key {
        cmd.arg("-i").arg(key).arg("-o").arg("IdentitiesOnly=yes");
    }
    let forward_spec = format!(
        "127.0.0.1:{local_port}:127.0.0.1:{}",
        opts.remote_attach_port
    );
    cmd.arg("-L")
        .arg(forward_spec)
        .arg(&opts.destination)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn SSH forward via {}", opts.ssh_bin.display()))?;

    Ok(ManagedSshTunnel {
        child: Arc::new(Mutex::new(Some(child))),
        gate: SessionGate::open(),
    })
}

async fn poll_tunnel_health(
    base_url: &str,
    tunnel: &mut ManagedSshTunnel,
    timeout: Duration,
) -> Result<desk_protocol::HealthResponse> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(exit_desc) = check_child_exited(&tunnel.child) {
            bail!("포워드를 올리지 못했습니다 ({exit_desc})");
        }
        match DeskClient::probe_health(base_url).await {
            Ok(health) => return Ok(health),
            Err(last_err) => {
                if Instant::now() >= deadline {
                    bail!("포워드 너머 /api/health 응답 시간 초과: {last_err}");
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        }
    }
}

fn check_child_exited(slot: &Arc<Mutex<Option<Child>>>) -> Option<String> {
    let mut guard = slot.lock().expect("ssh child lock");
    let child = guard.as_mut()?;
    match child.try_wait() {
        Ok(Some(status)) => {
            let mut msg = format!("ssh exited with {status}");
            if let Some(mut child) = guard.take()
                && let Some(mut stderr) = child.stderr.take()
            {
                let mut buf = String::new();
                let _ = std::io::Read::read_to_string(&mut stderr, &mut buf);
                let trimmed = buf.trim();
                if !trimmed.is_empty() {
                    msg = format!("{msg}: {trimmed}");
                }
            }
            Some(msg)
        }
        Ok(None) => None,
        Err(err) => Some(format!("failed to poll ssh child: {err}")),
    }
}

fn spawn_ssh_exit_watcher(
    child_slot: Arc<Mutex<Option<Child>>>,
    gate: SessionGate,
    revoke_on_exit: bool,
    on_exit: Option<async_channel::Sender<BackendMsg>>,
) {
    tokio::spawn(async move {
        loop {
            if gate.is_revoked() {
                break;
            }
            if let Some(reason) = check_child_exited(&child_slot) {
                if revoke_on_exit {
                    gate.revoke();
                }
                if let Some(tx) = &on_exit {
                    let _ = tx.send(BackendMsg::RemoteTunnelExited { reason }).await;
                }
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
}

fn default_device_label() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("USER").map(|u| format!("{u}-gpui")))
        .unwrap_or_else(|_| "desk-gpui".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener as TokioTcpListener;

    fn make_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-remote-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable_script(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, content).expect("write script");
        let mut perms = fs::metadata(&path).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod");
        path
    }

    fn assert_secret_absent_from_tree(root: &Path, needle: &str) {
        for entry in fs::read_dir(root).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                assert_secret_absent_from_tree(&path, needle);
            } else if let Ok(bytes) = fs::read(&path) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    !text.contains(needle),
                    "secret '{needle}' leaked to disk file {}",
                    path.display()
                );
            }
        }
    }

    async fn spawn_mock_attach_server(
        health_instance: &'static str,
        health_version: &'static str,
        cookie_secret: &'static str,
    ) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TokioTcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let health_hits = Arc::new(AtomicUsize::new(0));
        let exchange_hits = Arc::new(AtomicUsize::new(0));
        let h_hits = health_hits.clone();
        let e_hits = exchange_hits.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let h_hits = h_hits.clone();
                let e_hits = e_hits.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /api/health ") {
                        h_hits.fetch_add(1, Ordering::SeqCst);
                        let body = format!(
                            r#"{{"ok":true,"name":"agentflow","version":"{health_version}","uptimeSec":12,"instanceId":"{health_instance}","hostMode":"boot-hold"}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if req.starts_with("POST /api/auth/device/exchange ") {
                        e_hits.fetch_add(1, Ordering::SeqCst);
                        let body = format!(
                            r#"{{"sessionId":"sess-remote-1","scope":"desktop:attach","boundOrigin":"http://127.0.0.1:{port}","expiresAt":"2026-11-27T18:00:00Z","instanceId":"{health_instance}","serverVersion":"{health_version}"}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: codeden_attach_4327={cookie_secret}; HttpOnly; SameSite=Strict; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        (port, health_hits, exchange_hits)
    }

    fn fake_ssh_forwarding_script(
        target_port: u16,
        issue_code: &str,
        issue_instance: &str,
        issue_version: &str,
        pid_file: &Path,
    ) -> String {
        format!(
            r#"#!/bin/sh
is_forward=0
local_port=""
for arg in "$@"; do
  if [ "$arg" = "-N" ]; then
    is_forward=1
  fi
  case "$arg" in
    127.0.0.1:*:127.0.0.1:*)
      local_port=$(printf '%s' "$arg" | cut -d: -f2)
      ;;
  esac
done
if [ "$is_forward" = "0" ]; then
  printf '{{"code":"{issue_code}","instanceId":"{issue_instance}","version":"{issue_version}"}}\n'
  exit 0
fi
echo $$ > "{pid_file}"
exec python3 -c '
import socket, threading, sys
lp = int(sys.argv[1])
tp = int(sys.argv[2])
srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", lp))
srv.listen(16)
def pipe(src, dst):
    try:
        while True:
            data = src.recv(4096)
            if not data: break
            dst.sendall(data)
    except Exception:
        pass
    finally:
        try: dst.shutdown(socket.SHUT_WR)
        except Exception: pass
while True:
    c, _ = srv.accept()
    u = socket.create_connection(("127.0.0.1", tp))
    threading.Thread(target=pipe, args=(c, u), daemon=True).start()
    threading.Thread(target=pipe, args=(u, c), daemon=True).start()
' "$local_port" "{target_port}"
"#,
            pid_file = pid_file.display()
        )
    }

    fn parse_test_args(argv: &[&str]) -> Args {
        clap::Parser::try_parse_from(argv).expect("parse test args")
    }

    #[tokio::test]
    async fn remote_attach_forward_failure_never_falls_back_to_local_server() {
        let dir = make_temp_dir("fwd-fail");
        let ssh_issue_fail = write_executable_script(
            &dir,
            "fake-ssh-issue-fail.sh",
            r#"#!/bin/sh
echo "ssh: connect to host 10.6.4.21 port 22: Operation timed out" >&2
exit 255
"#,
        );
        let ssh_fwd_fail = write_executable_script(
            &dir,
            "fake-ssh-fwd-fail.sh",
            r#"#!/bin/sh
for arg in "$@"; do
  if [ "$arg" = "-N" ]; then
    echo "bind [127.0.0.1]:52310: Address already in use" >&2
    exit 255
  fi
done
printf '{"code":"ONE_TIME_FAIL_CODE","instanceId":"inst-1","version":"0.9.1"}\n'
"#,
        );
        let (mock_port, _health_hits, _exchange_hits) =
            spawn_mock_attach_server("inst-ACTUAL-999", "0.9.1", "COOKIE_NEVER_USED").await;
        let pid_file = dir.join("ssh-mismatch.pid");
        let ssh_mismatch = write_executable_script(
            &dir,
            "fake-ssh-mismatch.sh",
            &fake_ssh_forwarding_script(
                mock_port,
                "SECRET_CODE_NEVER_SENT",
                "inst-EXPECTED-111",
                "0.9.1",
                &pid_file,
            ),
        );

        let local_autostart_calls = Arc::new(AtomicUsize::new(0));

        let empty_dest_args = parse_test_args(&["desk-gpui", "--remote-ssh", ""]);
        let issue_fail_args = parse_test_args(&[
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--ssh-bin",
            ssh_issue_fail.to_str().expect("utf8 path"),
        ]);
        let fwd_fail_args = parse_test_args(&[
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--ssh-bin",
            ssh_fwd_fail.to_str().expect("utf8 path"),
        ]);
        let mismatch_args = parse_test_args(&[
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--ssh-bin",
            ssh_mismatch.to_str().expect("utf8 path"),
        ]);

        let expected_stages = [
            (&empty_dest_args, RemoteAttachFailureStage::Destination),
            (&issue_fail_args, RemoteAttachFailureStage::IssueCode),
            (&fwd_fail_args, RemoteAttachFailureStage::Forward),
            (&mismatch_args, RemoteAttachFailureStage::VerifyExchange),
        ];

        for (args, expected_stage) in expected_stages {
            let calls = local_autostart_calls.clone();
            let mut snapshots = Vec::new();
            let outcome = resolve_remote_or_local_with_autostart(
                args,
                None,
                |progress| snapshots.push(progress),
                move || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok("unexpected-local-fallback")
                },
            )
            .await
            .expect("bootstrap outcome");
            assert_eq!(
                local_autostart_calls.load(Ordering::SeqCst),
                0,
                "remote attach failure at {expected_stage:?} must never invoke local autostart"
            );
            match outcome {
                StartupBootstrapOutcome::RemoteFailed(failure) => {
                    assert_eq!(failure.stage, expected_stage);
                    let last = snapshots.last().expect("at least one progress snapshot");
                    assert_eq!(last.failed_stage(), Some(expected_stage));
                    assert!(last.fallback_prevented_notice.is_some());
                    match expected_stage {
                        RemoteAttachFailureStage::Destination => {
                            assert!(matches!(
                                last.step_destination,
                                RemoteAttachStepState::Failed(_)
                            ));
                            assert_eq!(last.step_issue_code, RemoteAttachStepState::Pending);
                            assert_eq!(last.step_forward, RemoteAttachStepState::Pending);
                            assert_eq!(last.step_verify_exchange, RemoteAttachStepState::Pending);
                        }
                        RemoteAttachFailureStage::IssueCode => {
                            assert_eq!(last.step_destination, RemoteAttachStepState::Done);
                            assert!(matches!(
                                last.step_issue_code,
                                RemoteAttachStepState::Failed(_)
                            ));
                            assert_eq!(last.step_forward, RemoteAttachStepState::Pending);
                            assert_eq!(last.step_verify_exchange, RemoteAttachStepState::Pending);
                        }
                        RemoteAttachFailureStage::Forward => {
                            assert_eq!(last.step_destination, RemoteAttachStepState::Done);
                            assert_eq!(last.step_issue_code, RemoteAttachStepState::Done);
                            assert!(matches!(
                                last.step_forward,
                                RemoteAttachStepState::Failed(_)
                            ));
                            assert_eq!(last.step_verify_exchange, RemoteAttachStepState::Pending);
                        }
                        RemoteAttachFailureStage::VerifyExchange => {
                            assert_eq!(last.step_destination, RemoteAttachStepState::Done);
                            assert_eq!(last.step_issue_code, RemoteAttachStepState::Done);
                            assert_eq!(last.step_forward, RemoteAttachStepState::Done);
                            assert!(matches!(
                                last.step_verify_exchange,
                                RemoteAttachStepState::Failed(_)
                            ));
                        }
                    }
                }
                other => panic!(
                    "expected RemoteFailed({expected_stage:?}), got {}",
                    match other {
                        StartupBootstrapOutcome::RemoteConnected(_) => "RemoteConnected",
                        StartupBootstrapOutcome::RemoteFailed(_) => "RemoteFailed",
                        StartupBootstrapOutcome::Local(_) => "Local",
                    }
                ),
            }
        }

        let local_args = parse_test_args(&["desk-gpui"]);
        let calls = local_autostart_calls.clone();
        let local_outcome = resolve_remote_or_local_with_autostart(
            &local_args,
            None,
            |_| {},
            move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok("local-desk")
            },
        )
        .await
        .expect("local bootstrap");
        assert!(matches!(
            local_outcome,
            StartupBootstrapOutcome::Local("local-desk")
        ));
        assert_eq!(local_autostart_calls.load(Ordering::SeqCst), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_startup_with_autostart_isolates_remote_failures_and_tracks_live_steps() {
        let dir = make_temp_dir("startup-seam");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio rt");

        let ssh_fwd_fail = write_executable_script(
            &dir,
            "fake-ssh-fwd-fail.sh",
            r#"#!/bin/sh
for arg in "$@"; do
  if [ "$arg" = "-N" ]; then
    echo "forward refused" >&2
    exit 255
  fi
done
printf '{"code":"CODE-1","instanceId":"inst-1","version":"0.9.1"}\n'
"#,
        );
        let remote_args = parse_test_args(&[
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--ssh-bin",
            ssh_fwd_fail.to_str().expect("utf8 path"),
        ]);

        let autostart_calls = Arc::new(AtomicUsize::new(0));
        let calls_for_remote = autostart_calls.clone();
        let mut snapshots = Vec::new();
        let outcome = resolve_startup_with_autostart(
            &rt,
            &remote_args,
            None,
            |p| snapshots.push(p),
            move || {
                calls_for_remote.fetch_add(1, Ordering::SeqCst);
                Ok("local-fallback")
            },
        )
        .expect("startup outcome");
        assert_eq!(autostart_calls.load(Ordering::SeqCst), 0);
        assert!(matches!(
            outcome,
            StartupBootstrapOutcome::RemoteFailed(RemoteAttachFailure {
                stage: RemoteAttachFailureStage::Forward,
                ..
            })
        ));
        assert!(
            snapshots
                .iter()
                .any(|p| p.step_destination == RemoteAttachStepState::Active)
        );
        assert!(snapshots.iter().any(|p| {
            p.step_destination == RemoteAttachStepState::Done
                && p.step_issue_code == RemoteAttachStepState::Active
        }));
        assert!(snapshots.iter().any(|p| {
            p.step_issue_code == RemoteAttachStepState::Done
                && p.step_forward == RemoteAttachStepState::Active
        }));
        assert!(matches!(
            snapshots.last().map(|p| &p.step_forward),
            Some(RemoteAttachStepState::Failed(_))
        ));

        let (mock_port, _h, _e) = rt.block_on(spawn_mock_attach_server(
            "inst-live-1",
            "0.9.1",
            "SYNTHETIC_LIVE_COOKIE",
        ));
        let pid_file = dir.join("ssh-ok.pid");
        let ssh_ok = write_executable_script(
            &dir,
            "fake-ssh-ok.sh",
            &fake_ssh_forwarding_script(
                mock_port,
                "SYNTHETIC_LIVE_CODE",
                "inst-live-1",
                "0.9.1",
                &pid_file,
            ),
        );
        let ok_args = parse_test_args(&[
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--remote-attach-port",
            &mock_port.to_string(),
            "--ssh-bin",
            ssh_ok.to_str().expect("utf8 path"),
        ]);
        let calls_for_ok = autostart_calls.clone();
        let mut ok_snapshots = Vec::new();
        let ok_outcome = resolve_startup_with_autostart(
            &rt,
            &ok_args,
            None,
            |p| ok_snapshots.push(p),
            move || {
                calls_for_ok.fetch_add(1, Ordering::SeqCst);
                Ok("local-fallback")
            },
        )
        .expect("ok startup");
        assert_eq!(autostart_calls.load(Ordering::SeqCst), 0);
        match ok_outcome {
            StartupBootstrapOutcome::RemoteConnected(mut attached) => {
                assert_eq!(attached.instance_id, "inst-live-1");
                attached.tunnel.shutdown();
            }
            _ => panic!("expected RemoteConnected"),
        }
        assert!(
            ok_snapshots
                .iter()
                .any(|p| p.step_destination == RemoteAttachStepState::Active)
        );
        assert!(
            ok_snapshots
                .iter()
                .any(|p| p.step_issue_code == RemoteAttachStepState::Active)
        );
        assert!(ok_snapshots.iter().any(|p| {
            p.step_forward == RemoteAttachStepState::Active && p.local_port.is_some()
        }));
        assert!(ok_snapshots.iter().any(|p| {
            p.step_verify_exchange == RemoteAttachStepState::Active && p.local_port.is_some()
        }));
        let final_snap = ok_snapshots.last().expect("final snapshot");
        assert_eq!(final_snap.step_destination, RemoteAttachStepState::Done);
        assert_eq!(final_snap.step_issue_code, RemoteAttachStepState::Done);
        assert_eq!(final_snap.step_forward, RemoteAttachStepState::Done);
        assert_eq!(final_snap.step_verify_exchange, RemoteAttachStepState::Done);
        assert_eq!(final_snap.remote_port, Some(mock_port));
        assert!(final_snap.fallback_prevented_notice.is_none());

        let local_args = parse_test_args(&["desk-gpui"]);
        let calls_for_local = autostart_calls.clone();
        let local_outcome = resolve_startup_with_autostart(
            &rt,
            &local_args,
            None,
            |_| {},
            move || {
                calls_for_local.fetch_add(1, Ordering::SeqCst);
                Ok("local-desk")
            },
        )
        .expect("local startup");
        assert!(matches!(
            local_outcome,
            StartupBootstrapOutcome::Local("local-desk")
        ));
        assert_eq!(autostart_calls.load(Ordering::SeqCst), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_attach_instance_mismatch_aborts_before_sending_device_code() {
        let dir = make_temp_dir("mismatch");
        let (mock_port, health_hits, exchange_hits) =
            spawn_mock_attach_server("inst-ACTUAL-999", "0.9.1", "COOKIE_NEVER_USED").await;
        let pid_file = dir.join("ssh.pid");
        let script = fake_ssh_forwarding_script(
            mock_port,
            "SECRET_CODE_NEVER_SENT",
            "inst-EXPECTED-111",
            "0.9.1",
            &pid_file,
        );
        let ssh_bin = write_executable_script(&dir, "fake-ssh.sh", &script);
        let opts = RemoteAttachOptions {
            destination: "afdesk@10.6.4.21".to_string(),
            ssh_key: None,
            remote_attach_port: 4327,
            ssh_bin,
            device_label: "test-mac".to_string(),
            health_timeout: Duration::from_secs(5),
            revoke_on_exit: true,
        };
        let err = match connect_remote_desk(&opts, None).await {
            Ok(_) => panic!("expected instance mismatch error"),
            Err(err) => err,
        };
        assert!(
            err.to_string().contains("instance mismatch"),
            "unexpected error: {err}"
        );
        assert!(health_hits.load(Ordering::SeqCst) >= 1);
        assert_eq!(
            exchange_hits.load(Ordering::SeqCst),
            0,
            "device exchange MUST NOT be called when instanceId mismatches"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_attach_blocks_rogue_server_after_ssh_exit_and_writes_zero_secrets_to_disk() {
        let dir = make_temp_dir("rogue-block");
        let isolated_state = dir.join("isolated-home");
        fs::create_dir_all(&isolated_state).expect("mkdir");
        let (mock_port, _health_hits, exchange_hits) =
            spawn_mock_attach_server("inst-ok-1", "0.9.1", "SYNTHETIC_COOKIE_DO_NOT_LEAK").await;
        let pid_file = dir.join("ssh.pid");
        let script = fake_ssh_forwarding_script(
            mock_port,
            "SYNTHETIC_CODE_DO_NOT_PERSIST",
            "inst-ok-1",
            "0.9.1",
            &pid_file,
        );
        let ssh_bin = write_executable_script(&dir, "fake-ssh.sh", &script);

        let (tx, rx) = async_channel::unbounded();
        let opts = RemoteAttachOptions {
            destination: "afdesk@10.6.4.21".to_string(),
            ssh_key: None,
            remote_attach_port: 4327,
            ssh_bin: ssh_bin.clone(),
            device_label: "test-mac".to_string(),
            health_timeout: Duration::from_secs(5),
            revoke_on_exit: true,
        };
        let mut attached = connect_remote_desk(&opts, Some(tx))
            .await
            .expect("attach succeeds");
        assert_eq!(exchange_hits.load(Ordering::SeqCst), 1);

        assert_secret_absent_from_tree(&isolated_state, "SYNTHETIC_CODE_DO_NOT_PERSIST");
        assert_secret_absent_from_tree(&isolated_state, "SYNTHETIC_COOKIE_DO_NOT_LEAK");

        let reused_port = attached.local_port;
        {
            let mut guard = attached.tunnel.child.lock().expect("lock");
            if let Some(child) = guard.as_mut() {
                let _ = child.kill();
            }
        }

        let exited_msg = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("watcher notifies exit")
            .expect("msg");
        assert!(matches!(exited_msg, BackendMsg::RemoteTunnelExited { .. }));
        assert!(attached.tunnel.gate().is_revoked());

        let rogue_listener = TokioTcpListener::bind(("127.0.0.1", reused_port))
            .await
            .expect("rogue server binds same port");
        let rogue_hits = Arc::new(AtomicUsize::new(0));
        let rogue_cookie_seen = Arc::new(AtomicUsize::new(0));
        let rh = rogue_hits.clone();
        let rc = rogue_cookie_seen.clone();
        let rogue_task = tokio::spawn(async move {
            if let Ok((mut s, _)) = rogue_listener.accept().await {
                rh.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let txt = String::from_utf8_lossy(&buf[..n]);
                if txt.contains("SYNTHETIC_COOKIE_DO_NOT_LEAK") {
                    rc.fetch_add(1, Ordering::SeqCst);
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    )
                    .await;
            }
        });

        let post_exit = attached.client.get_host_status().await;
        assert!(matches!(post_exit, Err(DeskError::SessionRevoked)));
        assert_eq!(rogue_hits.load(Ordering::SeqCst), 0);
        assert_eq!(rogue_cookie_seen.load(Ordering::SeqCst), 0);
        rogue_task.abort();
        attached.tunnel.shutdown();

        let mut unguarded_opts = opts;
        unguarded_opts.revoke_on_exit = false;
        let (tx2, rx2) = async_channel::unbounded();
        let mut leaked_attach = connect_remote_desk(&unguarded_opts, Some(tx2))
            .await
            .expect("unguarded attach");
        let leaked_port = leaked_attach.local_port;
        {
            let mut guard = leaked_attach.tunnel.child.lock().expect("lock");
            if let Some(child) = guard.as_mut() {
                let _ = child.kill();
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), rx2.recv())
            .await
            .expect("watcher notifies exit");
        let rogue_listener2 = TokioTcpListener::bind(("127.0.0.1", leaked_port))
            .await
            .expect("rogue server 2 binds same port");
        let leaked_hits = Arc::new(AtomicUsize::new(0));
        let lh = leaked_hits.clone();
        let rogue_task2 = tokio::spawn(async move {
            if let Ok((mut s, _)) = rogue_listener2.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let txt = String::from_utf8_lossy(&buf[..n]);
                if txt.contains("SYNTHETIC_COOKIE_DO_NOT_LEAK") {
                    lh.fetch_add(1, Ordering::SeqCst);
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    )
                    .await;
            }
        });
        let _ = leaked_attach.client.get_host_status().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), rogue_task2).await;
        assert_eq!(
            leaked_hits.load(Ordering::SeqCst),
            1,
            "disable-to-fail check: disabling SessionGate revoke must expose cookie leak"
        );
        leaked_attach.tunnel.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_attach_static_boundary_zero_af_spawn_and_zero_remotes_json() {
        let crates_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates dir");
        let mut stack = vec![crates_root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).expect("read_dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|n| n == "target") {
                        continue;
                    }
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let src = fs::read_to_string(&path).expect("read rs");
                    let is_self = path.file_name().is_some_and(|n| n == "remote_attach.rs");
                    if is_self {
                        continue;
                    }
                    assert!(
                        !src.contains("Command::new(\"af\")")
                            && !src.contains("Command::new(\"afx\")"),
                        "GPUI must never spawn `af`/`afx`: {}",
                        path.display()
                    );
                    assert!(
                        !src.contains("remotes.json"),
                        "GPUI must never read ~/.config/af/remotes.json: {}",
                        path.display()
                    );
                }
            }
        }
    }

    #[test]
    fn monotonic_revision_guard_drops_stale_and_allows_epoch_and_resync_resets() {
        let mut guard = MonotonicRevisionGuard::with_connection_epoch(1);
        assert_eq!(guard.last_applied(), None);

        assert!(guard.accept_at_least(RevisionStamp::new(1, 0, 5)));
        assert!(guard.accept_at_least(RevisionStamp::new(1, 0, 5)));
        assert!(guard.accept_at_least(RevisionStamp::new(1, 0, 12)));
        assert!(!guard.accept_at_least(RevisionStamp::new(1, 0, 11)));
        assert!(!guard.accept_at_least(RevisionStamp::new(0, 99, 999)));
        assert_eq!(guard.last_applied(), Some(RevisionStamp::new(1, 0, 12)));

        assert!(guard.accept_at_least(RevisionStamp::new(1, 1, 2)));
        assert!(!guard.accept_at_least(RevisionStamp::new(1, 0, 500)));
        assert!(!guard.accept_at_least(RevisionStamp::new(1, 1, 1)));
        assert!(guard.accept_at_least(RevisionStamp::new(1, 1, 3)));

        guard.reset_for_connection_epoch(2);
        assert_eq!(guard.last_applied(), None);
        assert!(!guard.accept_at_least(RevisionStamp::new(1, 5, 999)));
        assert!(guard.accept_at_least(RevisionStamp::new(2, 0, 1)));
    }

    #[test]
    fn monotonic_revision_guard_strict_status_rejects_duplicates_and_pre_transition_responses() {
        let mut guard = MonotonicRevisionGuard::with_connection_epoch(1);
        assert!(guard.accept_strict(RevisionStamp::new(1, 0, 1)));
        assert!(!guard.accept_strict(RevisionStamp::new(1, 0, 1)));
        assert!(guard.accept_strict(RevisionStamp::new(1, 0, 3)));
        assert!(!guard.accept_strict(RevisionStamp::new(1, 0, 2)));

        guard.advance_resync_epoch(1, 1);
        assert!(!guard.accept_strict(RevisionStamp::new(1, 0, 99)));
        assert!(guard.accept_strict(RevisionStamp::new(1, 1, 1)));

        let step1 = RemoteAttachProgress::checking_destination("host");
        let step2 = RemoteAttachProgress::connecting("host");
        let step4 = RemoteAttachProgress::verifying_exchange("host", 4327, Some(4327));
        let done = RemoteAttachProgress::connected("host", 4327, Some(4327));

        let mut progress_guard = MonotonicRevisionGuard::new();
        progress_guard.reset_for_connection_epoch(1);
        assert!(progress_guard.accept_strict(RevisionStamp::new(1, 0, step1.stage_revision())));
        assert!(progress_guard.accept_strict(RevisionStamp::new(1, 0, step4.stage_revision())));
        assert!(!progress_guard.accept_strict(RevisionStamp::new(1, 0, step2.stage_revision())));
        assert!(progress_guard.accept_strict(RevisionStamp::new(1, 0, done.stage_revision())));

        progress_guard.reset_for_connection_epoch(2);
        assert!(progress_guard.accept_strict(RevisionStamp::new(2, 0, step1.stage_revision())));
    }
}
