use std::fmt;
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use desk_protocol::{
    DeskClient, DeskError, DeviceExchangeRequest, HostMode, SessionGate, SshSessionIssueOutput,
};
use ring::digest;
use ring::hmac;

use crate::backend::BackendMsg;
use crate::cli::Args;

const ALLOWED_HOST_KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "ssh-rsa",
];

const LOCAL_FALLBACK_PREVENTED_NOTICE: &str = "로컬 서버를 대신 띄우지 않았습니다. 띄웠다면 이 Mac의 작업 기록을 원격 서버 기록으로 착각할 수 있습니다.";

#[derive(Debug, Clone)]
pub struct RemoteAttachOptions {
    pub destination: String,
    pub ssh_key: Option<PathBuf>,
    pub ssh_port: Option<u16>,
    pub known_hosts_path: Option<PathBuf>,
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
            ssh_port: args.ssh_port.filter(|&p| p > 0),
            known_hosts_path: None,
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
    let ssh_port = opts.ssh_port;
    let known_hosts_path = opts.known_hosts_path.clone();
    let destination = opts.destination.clone();

    let output = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(&ssh_bin);
        if let Some(port) = ssh_port {
            if port == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "ssh port must be non-zero",
                ));
            }
            cmd.arg("-p").arg(port.to_string());
        }
        if let Some(key) = &ssh_key {
            cmd.arg("-i").arg(key).arg("-o").arg("IdentitiesOnly=yes");
        }
        if let Some(kh) = &known_hosts_path {
            cmd.arg("-o")
                .arg(format!("UserKnownHostsFile={}", kh.display()));
        }
        cmd.arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("StrictHostKeyChecking=yes")
            .arg("-o")
            .arg("ConnectTimeout=10")
            .arg("-o")
            .arg("ServerAliveInterval=5")
            .arg("-o")
            .arg("ServerAliveCountMax=3")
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
        .arg("StrictHostKeyChecking=yes")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-o")
        .arg("ServerAliveInterval=5")
        .arg("-o")
        .arg("ServerAliveCountMax=3");
    if let Some(port) = opts.ssh_port {
        if port == 0 {
            bail!("ssh port must be non-zero");
        }
        cmd.arg("-p").arg(port.to_string());
    }
    if let Some(key) = &opts.ssh_key {
        cmd.arg("-i").arg(key).arg("-o").arg("IdentitiesOnly=yes");
    }
    if let Some(kh) = &opts.known_hosts_path {
        cmd.arg("-o")
            .arg(format!("UserKnownHostsFile={}", kh.display()));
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

pub(crate) fn default_device_label() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("USER").map(|u| format!("{u}-gpui")))
        .unwrap_or_else(|_| "desk-gpui".to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFingerprintCheck {
    Trusted,
    UnknownHost {
        host: String,
        port: u16,
        key_type: String,
        fingerprint_sha256: String,
        known_hosts_entry: String,
    },
    FingerprintMismatch {
        host: String,
        port: u16,
        expected_fingerprint: String,
        observed_fingerprint: String,
    },
    Unreachable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOnboardingProbeStep {
    LocateHost,
    MintAttachCode,
    OpenTunnel,
    VerifyServer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostOnboardingProbeOutcome {
    Verified {
        host_mode: Option<HostMode>,
        server_version: String,
        can_resume: bool,
    },
    UnknownHost {
        host: String,
        port: u16,
        key_type: String,
        fingerprint_sha256: String,
        known_hosts_entry: String,
    },
    FingerprintMismatch {
        host: String,
        port: u16,
        expected_fingerprint: String,
        observed_fingerprint: String,
    },
    KeyRejected {
        public_key_path: PathBuf,
        public_key_line: String,
    },
    Unreachable(String),
}

fn validate_ssh_host_and_port(host: &str, port: u16) -> std::result::Result<String, String> {
    if port == 0 {
        return Err("SSH 포트는 0일 수 없습니다.".to_string());
    }
    let trimmed = host.trim();
    if !crate::cloud_targets::is_safe_ssh_host(trimmed) {
        return Err("SSH 호스트 이름이 올바르지 않습니다.".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn format_known_hosts_host_token(host: &str, port: u16) -> String {
    let lower = host.to_ascii_lowercase();
    if port == 22 {
        lower
    } else {
        format!("[{lower}]:{port}")
    }
}

fn is_valid_base64_key(blob: &str) -> bool {
    !blob.is_empty()
        && blob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        && base64::engine::general_purpose::STANDARD
            .decode(blob)
            .is_ok()
}

fn is_safe_known_hosts_token(token: &str) -> bool {
    !token.is_empty()
        && !token.starts_with('-')
        && !token.starts_with('@')
        && !token.starts_with('|')
        && token.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'[' | b']' | b':')
        })
}

fn wildcard_pattern_matches(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn hashed_host_matches(token: &str, host_token: &str) -> bool {
    let Some(rest) = token.strip_prefix("|1|") else {
        return false;
    };
    let Some((salt_b64, expected_b64)) = rest.split_once('|') else {
        return false;
    };
    if salt_b64.is_empty() || expected_b64.is_empty() || expected_b64.contains('|') {
        return false;
    }
    let Ok(salt) = base64::engine::general_purpose::STANDARD.decode(salt_b64) else {
        return false;
    };
    let Ok(expected) = base64::engine::general_purpose::STANDARD.decode(expected_b64) else {
        return false;
    };
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
    let tag = hmac::sign(&key, host_token.as_bytes());
    let actual = tag.as_ref();
    actual.len() == expected.len() && actual == expected.as_slice()
}

fn host_field_matches_token(hosts_field: &str, host_token: &str) -> bool {
    let mut matched = false;
    for raw_pattern in hosts_field.split(',') {
        let pattern = raw_pattern.trim();
        if pattern.is_empty() {
            continue;
        }
        if let Some(neg) = pattern.strip_prefix('!') {
            if wildcard_pattern_matches(neg, host_token) {
                return false;
            }
        } else if pattern.starts_with("|1|") {
            if hashed_host_matches(pattern, host_token) {
                matched = true;
            }
        } else if wildcard_pattern_matches(pattern, host_token) {
            matched = true;
        }
    }
    matched
}

enum ParsedKnownHostsLine {
    Ignored,
    Entry {
        revoked: bool,
        hosts_field: String,
        key_type: String,
        key_blob: String,
    },
    Unparseable {
        hosts_field: String,
    },
}

fn parse_stored_known_hosts_line(line: &str) -> ParsedKnownHostsLine {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return ParsedKnownHostsLine::Ignored;
    }
    let mut parts = trimmed.split_whitespace();
    let Some(first) = parts.next() else {
        return ParsedKnownHostsLine::Ignored;
    };
    let (revoked, hosts_field) = if first == "@revoked" {
        let Some(hosts) = parts.next() else {
            return ParsedKnownHostsLine::Unparseable {
                hosts_field: String::new(),
            };
        };
        (true, hosts)
    } else if first == "@cert-authority" {
        return ParsedKnownHostsLine::Ignored;
    } else {
        (false, first)
    };
    let Some(key_type) = parts.next() else {
        return ParsedKnownHostsLine::Unparseable {
            hosts_field: hosts_field.to_string(),
        };
    };
    let Some(key_blob) = parts.next() else {
        return ParsedKnownHostsLine::Unparseable {
            hosts_field: hosts_field.to_string(),
        };
    };
    if !ALLOWED_HOST_KEY_TYPES.contains(&key_type) || !is_valid_base64_key(key_blob) {
        return ParsedKnownHostsLine::Unparseable {
            hosts_field: hosts_field.to_string(),
        };
    }
    ParsedKnownHostsLine::Entry {
        revoked,
        hosts_field: hosts_field.to_string(),
        key_type: key_type.to_string(),
        key_blob: key_blob.to_string(),
    }
}

pub fn parse_known_hosts_entry(
    line: &str,
) -> std::result::Result<(Vec<String>, String, String), String> {
    if line.chars().any(|c| c.is_control() || c == '\0') {
        return Err("known_hosts 항목에 제어 문자를 포함할 수 없습니다.".to_string());
    }
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
        return Err("known_hosts 항목 형식이 올바르지 않습니다.".to_string());
    }
    let mut parts = trimmed.split_whitespace();
    let Some(hosts_field) = parts.next() else {
        return Err("known_hosts 호스트 필드가 비어 있습니다.".to_string());
    };
    let Some(key_type) = parts.next() else {
        return Err("known_hosts 키 종류가 비어 있습니다.".to_string());
    };
    let Some(key_blob) = parts.next() else {
        return Err("known_hosts 공개키 데이터가 비어 있습니다.".to_string());
    };
    if !ALLOWED_HOST_KEY_TYPES.contains(&key_type) {
        return Err(format!(
            "지원하지 않는 SSH 호스트 키 종류입니다: {key_type}"
        ));
    }
    if !is_valid_base64_key(key_blob) {
        return Err("known_hosts 공개키 Base64 형식이 올바르지 않습니다.".to_string());
    }
    let hosts: Vec<String> = hosts_field.split(',').map(ToOwned::to_owned).collect();
    if hosts.is_empty() || !hosts.iter().all(|h| is_safe_known_hosts_token(h)) {
        return Err("known_hosts 호스트 토큰이 올바르지 않습니다.".to_string());
    }
    Ok((hosts, key_type.to_string(), key_blob.to_string()))
}

fn read_known_hosts_lines(path: &Path) -> std::result::Result<Vec<String>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("known_hosts가 심볼릭 링크이므로 신뢰할 수 없습니다.".to_string());
        }
        Ok(meta) if !meta.is_file() => {
            return Err("known_hosts가 일반 파일이 아닙니다.".to_string());
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("known_hosts를 확인하지 못했습니다: {err}")),
    }
    match fs::read_to_string(path) {
        Ok(content) => Ok(content.lines().map(ToOwned::to_owned).collect()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(format!("known_hosts를 읽지 못했습니다: {err}")),
    }
}

fn key_type_preference(key_type: &str) -> u8 {
    match key_type {
        "ssh-ed25519" => 0,
        "ecdsa-sha2-nistp256" => 1,
        "ecdsa-sha2-nistp384" => 2,
        "ecdsa-sha2-nistp521" => 3,
        "ssh-rsa" => 4,
        _ => 5,
    }
}

pub fn evaluate_observed_host_keys_against_known_hosts(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    observed_entries: &[String],
    compute_fingerprint: impl Fn(&str) -> std::result::Result<String, String>,
) -> HostFingerprintCheck {
    let clean_host = match validate_ssh_host_and_port(host, port) {
        Ok(h) => h,
        Err(msg) => return HostFingerprintCheck::Unreachable(msg),
    };
    let host_token = format_known_hosts_host_token(&clean_host, port);
    let mut parsed_observed: Vec<(String, String, String)> = Vec::new();
    for entry in observed_entries {
        let Ok((obs_hosts, obs_key_type, obs_key_blob)) = parse_known_hosts_entry(entry) else {
            continue;
        };
        if obs_hosts
            .iter()
            .any(|h| h.eq_ignore_ascii_case(&host_token))
        {
            let normalized = format!("{host_token} {obs_key_type} {obs_key_blob}");
            parsed_observed.push((obs_key_type, obs_key_blob, normalized));
        }
    }
    if parsed_observed.is_empty() {
        return HostFingerprintCheck::Unreachable(
            "호스트에서 유효한 공개키를 받지 못했습니다.".to_string(),
        );
    }
    parsed_observed.sort_by_key(|(kt, _, _)| key_type_preference(kt));

    let existing_lines = match read_known_hosts_lines(known_hosts_path) {
        Ok(lines) => lines,
        Err(msg) => return HostFingerprintCheck::Unreachable(msg),
    };

    let mut stored_valid: Vec<(String, String, String)> = Vec::new();
    let mut stored_revoked: Vec<(String, String)> = Vec::new();
    for line in &existing_lines {
        match parse_stored_known_hosts_line(line) {
            ParsedKnownHostsLine::Ignored => {}
            ParsedKnownHostsLine::Unparseable { hosts_field } => {
                if !hosts_field.is_empty() && host_field_matches_token(&hosts_field, &host_token) {
                    return HostFingerprintCheck::Unreachable(
                        "known_hosts의 일치하는 항목이 손상되어 확인할 수 없습니다.".to_string(),
                    );
                }
            }
            ParsedKnownHostsLine::Entry {
                revoked,
                hosts_field,
                key_type,
                key_blob,
            } => {
                if host_field_matches_token(&hosts_field, &host_token) {
                    if revoked {
                        stored_revoked.push((key_type, key_blob));
                    } else {
                        stored_valid.push((
                            key_type.clone(),
                            key_blob.clone(),
                            format!("{host_token} {key_type} {key_blob}"),
                        ));
                    }
                }
            }
        }
    }

    for (obs_kt, obs_blob, obs_norm) in &parsed_observed {
        if stored_revoked
            .iter()
            .any(|(rkt, rblob)| rkt == obs_kt && rblob == obs_blob)
        {
            let observed_fingerprint =
                compute_fingerprint(obs_norm).unwrap_or_else(|_| "revoked".to_string());
            return HostFingerprintCheck::FingerprintMismatch {
                host: clean_host,
                port,
                expected_fingerprint: "revoked".to_string(),
                observed_fingerprint,
            };
        }
    }

    for (obs_kt, obs_blob, _) in &parsed_observed {
        if stored_valid
            .iter()
            .any(|(skt, sblob, _)| skt == obs_kt && sblob == obs_blob)
        {
            return HostFingerprintCheck::Trusted;
        }
    }

    let primary = &parsed_observed[0];
    let observed_fingerprint = match compute_fingerprint(&primary.2) {
        Ok(fp) => fp,
        Err(msg) => return HostFingerprintCheck::Unreachable(msg),
    };

    if !stored_valid.is_empty() {
        let expected_entry = stored_valid
            .iter()
            .find(|(skt, _, _)| skt == &primary.0)
            .unwrap_or(&stored_valid[0]);
        let expected_fingerprint =
            compute_fingerprint(&expected_entry.2).unwrap_or_else(|_| "unknown".to_string());
        return HostFingerprintCheck::FingerprintMismatch {
            host: clean_host,
            port,
            expected_fingerprint,
            observed_fingerprint,
        };
    }

    HostFingerprintCheck::UnknownHost {
        host: clean_host,
        port,
        key_type: primary.0.clone(),
        fingerprint_sha256: observed_fingerprint,
        known_hosts_entry: primary.2.clone(),
    }
}

pub fn evaluate_host_fingerprint_against_known_hosts(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    observed_entry: &str,
    compute_fingerprint: impl Fn(&str) -> std::result::Result<String, String>,
) -> HostFingerprintCheck {
    evaluate_observed_host_keys_against_known_hosts(
        known_hosts_path,
        host,
        port,
        &[observed_entry.to_string()],
        compute_fingerprint,
    )
}

pub fn accept_verified_host_fingerprint(
    known_hosts_path: &Path,
    entry: &str,
) -> std::result::Result<(), String> {
    let (new_hosts, new_key_type, new_key_blob) = parse_known_hosts_entry(entry)?;
    if new_hosts.len() != 1 {
        return Err("known_hosts 항목에는 단일 호스트만 허용됩니다.".to_string());
    }
    let host_token = &new_hosts[0];
    let normalized = format!("{host_token} {new_key_type} {new_key_blob}");

    let parent = known_hosts_path
        .parent()
        .ok_or_else(|| "known_hosts 상위 경로가 없습니다.".to_string())?;
    if let Ok(meta) = fs::symlink_metadata(parent) {
        if meta.file_type().is_symlink() {
            return Err("known_hosts 상위 디렉터리가 심볼릭 링크입니다.".to_string());
        }
    } else {
        fs::create_dir_all(parent)
            .map_err(|err| format!("known_hosts 디렉터리를 만들지 못했습니다: {err}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }

    let lock_path = parent.join(".known_hosts.lock");
    if let Ok(meta) = fs::symlink_metadata(&lock_path)
        && meta.file_type().is_symlink()
    {
        return Err("known_hosts 잠금 파일이 심볼릭 링크입니다.".to_string());
    }
    let mut lock_opts = fs::OpenOptions::new();
    lock_opts.create(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        lock_opts.mode(0o600);
    }
    let lock_file = lock_opts
        .open(&lock_path)
        .map_err(|err| format!("known_hosts 잠금 파일을 열지 못했습니다: {err}"))?;
    lock_file
        .lock()
        .map_err(|err| format!("known_hosts 잠금 획득에 실패했습니다: {err}"))?;

    let existing_lines = read_known_hosts_lines(known_hosts_path)?;
    let mut exact_match_found = false;
    for line in &existing_lines {
        match parse_stored_known_hosts_line(line) {
            ParsedKnownHostsLine::Ignored => {}
            ParsedKnownHostsLine::Unparseable { hosts_field } => {
                if !hosts_field.is_empty() && host_field_matches_token(&hosts_field, host_token) {
                    return Err(
                        "known_hosts의 일치하는 항목이 손상되어 추가할 수 없습니다.".to_string()
                    );
                }
            }
            ParsedKnownHostsLine::Entry {
                revoked,
                hosts_field,
                key_type,
                key_blob,
            } => {
                if host_field_matches_token(&hosts_field, host_token) {
                    if revoked && key_type == new_key_type && key_blob == new_key_blob {
                        return Err("폐기된(@revoked) 호스트 키는 저장할 수 없습니다.".to_string());
                    }
                    if !revoked {
                        if key_type == new_key_type && key_blob == new_key_blob {
                            exact_match_found = true;
                        } else {
                            return Err("기존 known_hosts 항목과 키가 달라 덮어쓰지 않았습니다."
                                .to_string());
                        }
                    }
                }
            }
        }
    }

    if exact_match_found {
        return Ok(());
    }

    let existing_raw = match fs::read_to_string(known_hosts_path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("known_hosts를 읽지 못했습니다: {err}")),
    };
    let mut append_bytes = String::new();
    if !existing_raw.is_empty() && !existing_raw.ends_with('\n') {
        append_bytes.push('\n');
    }
    append_bytes.push_str(&normalized);
    append_bytes.push('\n');

    let mut open_opts = fs::OpenOptions::new();
    open_opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let mut file = open_opts
        .open(known_hosts_path)
        .map_err(|err| format!("known_hosts 파일을 열지 못했습니다: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|err| format!("known_hosts 권한 설정에 실패했습니다: {err}"))?;
    }
    file.write_all(append_bytes.as_bytes())
        .map_err(|err| format!("known_hosts 쓰기에 실패했습니다: {err}"))?;
    file.sync_all()
        .map_err(|err| format!("known_hosts 동기화에 실패했습니다: {err}"))?;
    Ok(())
}

pub fn compute_known_hosts_entry_fingerprint(entry: &str) -> std::result::Result<String, String> {
    let (_, _, key_blob) = parse_known_hosts_entry(entry)?;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&key_blob)
        .map_err(|_| "known_hosts 공개키 Base64 디코딩에 실패했습니다.".to_string())?;
    let hash = digest::digest(&digest::SHA256, &decoded);
    let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(hash.as_ref());
    Ok(format!("SHA256:{b64}"))
}

pub fn check_host_fingerprint(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
) -> HostFingerprintCheck {
    let clean_host = match validate_ssh_host_and_port(host, port) {
        Ok(h) => h,
        Err(msg) => return HostFingerprintCheck::Unreachable(msg),
    };
    let output = match Command::new("ssh-keyscan")
        .arg("-p")
        .arg(port.to_string())
        .arg("-t")
        .arg("ed25519,ecdsa,rsa")
        .arg("-T")
        .arg("5")
        .arg("--")
        .arg(&clean_host)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            return HostFingerprintCheck::Unreachable(format!("ssh-keyscan 실행 실패: {err}"));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return HostFingerprintCheck::Unreachable(format!(
            "호스트 키를 조회하지 못했습니다: {}",
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let entries: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect();
    evaluate_observed_host_keys_against_known_hosts(
        known_hosts_path,
        &clean_host,
        port,
        &entries,
        compute_known_hosts_entry_fingerprint,
    )
}

fn read_public_key_for_hint(ssh_key: Option<&Path>) -> (PathBuf, String) {
    let pub_path = match ssh_key {
        Some(path) => {
            if path.extension().is_some_and(|e| e == "pub") {
                path.to_path_buf()
            } else {
                let mut os = path.as_os_str().to_os_string();
                os.push(".pub");
                PathBuf::from(os)
            }
        }
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".ssh")
            .join("id_ed25519.pub"),
    };
    let pub_line = fs::read_to_string(&pub_path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    (pub_path, pub_line)
}

pub fn classify_ssh_probe_error(
    host: &str,
    port: u16,
    stderr: &str,
    ssh_key: Option<&Path>,
) -> HostOnboardingProbeOutcome {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("remote host identification has changed") {
        return HostOnboardingProbeOutcome::FingerprintMismatch {
            host: host.to_string(),
            port,
            expected_fingerprint: "known_hosts".to_string(),
            observed_fingerprint: "changed".to_string(),
        };
    }
    if lower.contains("permission denied") && lower.contains("publickey") {
        let (public_key_path, public_key_line) = read_public_key_for_hint(ssh_key);
        return HostOnboardingProbeOutcome::KeyRejected {
            public_key_path,
            public_key_line,
        };
    }
    HostOnboardingProbeOutcome::Unreachable(stderr.trim().to_string())
}

pub async fn probe_host_onboarding(
    opts: &RemoteAttachOptions,
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    on_step: impl FnMut(HostOnboardingProbeStep),
) -> HostOnboardingProbeOutcome {
    let host_owned = host.to_string();
    let kh_path = known_hosts_path.to_path_buf();
    probe_host_onboarding_with_checker(
        opts,
        known_hosts_path,
        host,
        port,
        move || {
            let h = host_owned.clone();
            let kh = kh_path.clone();
            tokio::task::spawn_blocking(move || check_host_fingerprint(&kh, &h, port))
        },
        on_step,
    )
    .await
}

async fn probe_host_onboarding_with_checker<F>(
    opts: &RemoteAttachOptions,
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    check_fn: F,
    mut on_step: impl FnMut(HostOnboardingProbeStep),
) -> HostOnboardingProbeOutcome
where
    F: FnOnce() -> tokio::task::JoinHandle<HostFingerprintCheck>,
{
    on_step(HostOnboardingProbeStep::LocateHost);
    let fp_check = check_fn()
        .await
        .unwrap_or_else(|err| HostFingerprintCheck::Unreachable(err.to_string()));
    match fp_check {
        HostFingerprintCheck::Trusted => {}
        HostFingerprintCheck::UnknownHost {
            host,
            port,
            key_type,
            fingerprint_sha256,
            known_hosts_entry,
        } => {
            return HostOnboardingProbeOutcome::UnknownHost {
                host,
                port,
                key_type,
                fingerprint_sha256,
                known_hosts_entry,
            };
        }
        HostFingerprintCheck::FingerprintMismatch {
            host,
            port,
            expected_fingerprint,
            observed_fingerprint,
        } => {
            return HostOnboardingProbeOutcome::FingerprintMismatch {
                host,
                port,
                expected_fingerprint,
                observed_fingerprint,
            };
        }
        HostFingerprintCheck::Unreachable(msg) => {
            return HostOnboardingProbeOutcome::Unreachable(msg);
        }
    }

    let mut probe_opts = opts.clone();
    probe_opts.ssh_port = Some(port);
    probe_opts.known_hosts_path = Some(known_hosts_path.to_path_buf());

    on_step(HostOnboardingProbeStep::MintAttachCode);
    let issued = match run_ssh_session_issue(&probe_opts).await {
        Ok(issued) => issued,
        Err(err) => {
            return classify_ssh_probe_error(host, port, &err.to_string(), opts.ssh_key.as_deref());
        }
    };

    on_step(HostOnboardingProbeStep::OpenTunnel);
    let local_port = match reserve_ephemeral_loopback_port() {
        Ok(p) => p,
        Err(err) => return HostOnboardingProbeOutcome::Unreachable(err.to_string()),
    };
    let mut tunnel = match spawn_ssh_forward_tunnel(&probe_opts, local_port) {
        Ok(t) => t,
        Err(err) => return HostOnboardingProbeOutcome::Unreachable(err.to_string()),
    };
    let base_url = format!("http://127.0.0.1:{local_port}");
    let health = match poll_tunnel_health(&base_url, &mut tunnel, probe_opts.health_timeout).await {
        Ok(h) => h,
        Err(err) => {
            tunnel.shutdown();
            return classify_ssh_probe_error(host, port, &err.to_string(), opts.ssh_key.as_deref());
        }
    };

    on_step(HostOnboardingProbeStep::VerifyServer);
    tunnel.shutdown();
    if !health.ok {
        return HostOnboardingProbeOutcome::Unreachable(
            "원격 서버가 정상 상태(ok=true)를 반환하지 않았습니다.".to_string(),
        );
    }
    let actual_instance = health.instance_id.unwrap_or_default();
    if actual_instance != issued.instance_id || health.version != issued.version {
        return HostOnboardingProbeOutcome::Unreachable(
            "원격 서버 신원 또는 버전이 일치하지 않습니다.".to_string(),
        );
    }
    let can_resume = matches!(health.host_mode, Some(HostMode::BootHold));
    HostOnboardingProbeOutcome::Verified {
        host_mode: health.host_mode,
        server_version: health.version,
        can_resume,
    }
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
            ssh_port: None,
            known_hosts_path: None,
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
            ssh_port: None,
            known_hosts_path: None,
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

    #[test]
    fn tofu_unknown_host_accept_and_mismatch_hard_block() {
        let dir = make_temp_dir("tofu");
        let kh_path = dir.join(".ssh").join("known_hosts");
        let entry_a = "100.88.12.34 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let entry_b = "100.88.12.34 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        let fake_fp = |line: &str| {
            if line.contains("AAAAIAAAA") {
                Ok("SHA256:fingerprintA".to_string())
            } else {
                Ok("SHA256:fingerprintB".to_string())
            }
        };

        let first = evaluate_host_fingerprint_against_known_hosts(
            &kh_path,
            "100.88.12.34",
            22,
            entry_a,
            fake_fp,
        );
        assert_eq!(
            first,
            HostFingerprintCheck::UnknownHost {
                host: "100.88.12.34".to_string(),
                port: 22,
                key_type: "ssh-ed25519".to_string(),
                fingerprint_sha256: "SHA256:fingerprintA".to_string(),
                known_hosts_entry: entry_a.to_string(),
            }
        );

        accept_verified_host_fingerprint(&kh_path, entry_a).expect("accept unknown host");
        #[cfg(unix)]
        {
            let mode = fs::metadata(&kh_path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            let dir_mode = fs::metadata(kh_path.parent().expect("parent"))
                .expect("dir meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
        }

        let trusted = evaluate_host_fingerprint_against_known_hosts(
            &kh_path,
            "100.88.12.34",
            22,
            entry_a,
            fake_fp,
        );
        assert_eq!(trusted, HostFingerprintCheck::Trusted);

        let mismatch = evaluate_host_fingerprint_against_known_hosts(
            &kh_path,
            "100.88.12.34",
            22,
            entry_b,
            fake_fp,
        );
        assert_eq!(
            mismatch,
            HostFingerprintCheck::FingerprintMismatch {
                host: "100.88.12.34".to_string(),
                port: 22,
                expected_fingerprint: "SHA256:fingerprintA".to_string(),
                observed_fingerprint: "SHA256:fingerprintB".to_string(),
            }
        );

        assert!(accept_verified_host_fingerprint(&kh_path, entry_b).is_err());
        let saved = fs::read_to_string(&kh_path).expect("read known_hosts");
        assert!(saved.contains("AAAAIAAAA"));
        assert!(!saved.contains("AAAAIBBBB"));

        accept_verified_host_fingerprint(&kh_path, entry_a).expect("idempotent re-accept");
        assert_eq!(
            fs::read_to_string(&kh_path).expect("read").lines().count(),
            1
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn known_hosts_and_probe_helpers_reject_malformed_and_classify_errors() {
        let dir = make_temp_dir("tofu-malformed");
        let kh_path = dir.join("known_hosts");
        for bad in [
            "",
            "# comment",
            "-oProxyCommand=id ssh-ed25519 AAAAC3",
            "host ssh-ed25519 AAAAC3\nhost2 ssh-ed25519 AAAAC3",
            "host ssh-dss AAAAC3",
            "host ssh-ed25519 not*base64!",
            "host1,host2 ssh-ed25519 AAAAC3",
            "|1|hashed ssh-ed25519 AAAAC3",
        ] {
            assert!(
                accept_verified_host_fingerprint(&kh_path, bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }

        #[cfg(unix)]
        {
            let link_path = dir.join("known_hosts_link");
            std::os::unix::fs::symlink(dir.join("target_kh"), &link_path).expect("symlink");
            assert!(
                accept_verified_host_fingerprint(
                    &link_path,
                    "100.88.12.34 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                )
                .is_err()
            );
        }

        let fp = compute_known_hosts_entry_fingerprint(
            "100.88.12.34 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        )
        .expect("compute sha256");
        assert!(fp.starts_with("SHA256:"));
        assert!(!fp.ends_with('='));

        let pub_file = dir.join("id_ed25519.pub");
        fs::write(&pub_file, "ssh-ed25519 AAAATEST user@mac\n").expect("write pub");
        let key_file = dir.join("id_ed25519");
        let rejected = classify_ssh_probe_error(
            "100.88.12.34",
            22,
            "afdesk@100.88.12.34: Permission denied (publickey).",
            Some(&key_file),
        );
        assert_eq!(
            rejected,
            HostOnboardingProbeOutcome::KeyRejected {
                public_key_path: pub_file,
                public_key_line: "ssh-ed25519 AAAATEST user@mac".to_string(),
            }
        );

        let generic =
            classify_ssh_probe_error("100.88.12.34", 2222, "Host key verification failed.", None);
        assert!(matches!(
            generic,
            HostOnboardingProbeOutcome::Unreachable(_)
        ));

        let changed = classify_ssh_probe_error(
            "100.88.12.34",
            2222,
            "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!",
            None,
        );
        assert!(matches!(
            changed,
            HostOnboardingProbeOutcome::FingerprintMismatch { port: 2222, .. }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tofu_handles_hashed_entries_revoked_keys_and_ecdsa_only_hosts() {
        let dir = make_temp_dir("tofu-hashed-revoked");
        let kh_path = dir.join("known_hosts");
        let salt = b"0123456789abcdef";
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, salt);
        let host = "100.88.12.34";
        let hash = hmac::sign(&key, host.as_bytes());
        let salt_b64 = base64::engine::general_purpose::STANDARD.encode(salt);
        let hash_b64 = base64::engine::general_purpose::STANDARD.encode(hash.as_ref());
        let key_a = "AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let key_b = "AAAAC3NzaC1lZDI1NTE5AAAAIBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        fs::write(
            &kh_path,
            format!("|1|{salt_b64}|{hash_b64} ssh-ed25519 {key_a}\n"),
        )
        .expect("write hashed");

        let trusted = evaluate_host_fingerprint_against_known_hosts(
            &kh_path,
            host,
            22,
            &format!("{host} ssh-ed25519 {key_a}"),
            compute_known_hosts_entry_fingerprint,
        );
        assert_eq!(trusted, HostFingerprintCheck::Trusted);

        let mismatch = evaluate_host_fingerprint_against_known_hosts(
            &kh_path,
            host,
            22,
            &format!("{host} ssh-ed25519 {key_b}"),
            compute_known_hosts_entry_fingerprint,
        );
        assert!(matches!(
            mismatch,
            HostFingerprintCheck::FingerprintMismatch { .. }
        ));
        assert!(
            accept_verified_host_fingerprint(&kh_path, &format!("{host} ssh-ed25519 {key_b}"))
                .is_err()
        );

        let revoked_path = dir.join("known_hosts_revoked");
        fs::write(
            &revoked_path,
            format!("@revoked {host} ssh-ed25519 {key_a}\n"),
        )
        .expect("write revoked");
        let revoked_check = evaluate_host_fingerprint_against_known_hosts(
            &revoked_path,
            host,
            22,
            &format!("{host} ssh-ed25519 {key_a}"),
            compute_known_hosts_entry_fingerprint,
        );
        assert!(matches!(
            revoked_check,
            HostFingerprintCheck::FingerprintMismatch {
                expected_fingerprint,
                ..
            } if expected_fingerprint == "revoked"
        ));
        assert!(
            accept_verified_host_fingerprint(&revoked_path, &format!("{host} ssh-ed25519 {key_a}"))
                .is_err()
        );

        let ecdsa_path = dir.join("known_hosts_ecdsa");
        let ecdsa_entry = format!("{host} ecdsa-sha2-nistp256 {key_a}");
        let ecdsa_unknown = evaluate_host_fingerprint_against_known_hosts(
            &ecdsa_path,
            host,
            22,
            &ecdsa_entry,
            compute_known_hosts_entry_fingerprint,
        );
        assert!(matches!(
            ecdsa_unknown,
            HostFingerprintCheck::UnknownHost { ref key_type, .. } if key_type == "ecdsa-sha2-nistp256"
        ));
        accept_verified_host_fingerprint(&ecdsa_path, &ecdsa_entry).expect("accept ecdsa");
        assert_eq!(
            evaluate_host_fingerprint_against_known_hosts(
                &ecdsa_path,
                host,
                22,
                &ecdsa_entry,
                compute_known_hosts_entry_fingerprint,
            ),
            HostFingerprintCheck::Trusted
        );

        let upper_kh = dir.join("known_hosts_upper");
        let lower_host = "example.com";
        let upper_hash = hmac::sign(&key, lower_host.as_bytes());
        let upper_hash_b64 = base64::engine::general_purpose::STANDARD.encode(upper_hash.as_ref());
        fs::write(
            &upper_kh,
            format!("|1|{salt_b64}|{upper_hash_b64} ssh-ed25519 {key_a}\n"),
        )
        .expect("write hashed lowercase host");
        let upper_mismatch = evaluate_host_fingerprint_against_known_hosts(
            &upper_kh,
            "Example.com",
            22,
            &format!("Example.com ssh-ed25519 {key_b}"),
            compute_known_hosts_entry_fingerprint,
        );
        assert!(matches!(
            upper_mismatch,
            HostFingerprintCheck::FingerprintMismatch { .. }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn probe_host_onboarding_tracks_steps_propagates_port_and_cleans_tunnel() {
        let dir = make_temp_dir("probe-steps");
        let kh_path = dir.join("known_hosts");
        let args_log = dir.join("ssh-args.log");
        let pid_file = dir.join("ssh-probe.pid");
        let (mock_port, _h, _e) =
            spawn_mock_attach_server("inst-probe-1", "0.9.1", "PROBE_UNUSED").await;
        let base_script =
            fake_ssh_forwarding_script(mock_port, "PROBE_CODE", "inst-probe-1", "0.9.1", &pid_file);
        let logging_script = base_script.replace(
            "#!/bin/sh\n",
            &format!("#!/bin/sh\necho \"$*\" >> \"{}\"\n", args_log.display()),
        );
        let ssh_bin = write_executable_script(&dir, "fake-ssh-probe.sh", &logging_script);
        let opts = RemoteAttachOptions {
            destination: "afdesk@100.88.12.34".to_string(),
            ssh_key: None,
            ssh_port: Some(2222),
            known_hosts_path: None,
            remote_attach_port: mock_port,
            ssh_bin,
            device_label: "test-mac".to_string(),
            health_timeout: Duration::from_secs(5),
            revoke_on_exit: true,
        };
        let mut steps = Vec::new();
        let outcome = probe_host_onboarding_with_checker(
            &opts,
            &kh_path,
            "100.88.12.34",
            2222,
            || tokio::spawn(async { HostFingerprintCheck::Trusted }),
            |step| steps.push(step),
        )
        .await;
        assert_eq!(
            steps,
            vec![
                HostOnboardingProbeStep::LocateHost,
                HostOnboardingProbeStep::MintAttachCode,
                HostOnboardingProbeStep::OpenTunnel,
                HostOnboardingProbeStep::VerifyServer,
            ]
        );
        assert_eq!(
            outcome,
            HostOnboardingProbeOutcome::Verified {
                host_mode: Some(HostMode::BootHold),
                server_version: "0.9.1".to_string(),
                can_resume: true,
            }
        );
        let logged = fs::read_to_string(&args_log).expect("read ssh args");
        assert!(logged.contains("-p 2222"), "{logged}");
        assert!(
            logged.contains(&format!("UserKnownHostsFile={}", kh_path.display())),
            "{logged}"
        );
        assert!(logged.contains("StrictHostKeyChecking=yes"), "{logged}");
        let _ = fs::remove_dir_all(&dir);
    }
}
