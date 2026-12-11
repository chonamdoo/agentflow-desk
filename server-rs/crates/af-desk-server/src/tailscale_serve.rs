use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, watch};
use url::Url;

use crate::auth::IngressMode;
use crate::config::HostMode;
use crate::server::{MAX_CONCURRENT_CONNECTIONS, ServerState, serve_ingress_listener};

pub const DEFAULT_TAILSCALE_SERVE_PORT: u16 = 443;
pub const DEFAULT_RESTORE_RETRY_DELAYS: &[Duration] = &[
    Duration::from_millis(150),
    Duration::from_millis(300),
    Duration::from_millis(600),
    Duration::from_millis(1200),
    Duration::from_millis(2400),
];
const TAILSCALE_COMMAND_TIMEOUT: Duration = Duration::from_millis(3500);
const TAILSCALE_SERVE_TIMEOUT: Duration = Duration::from_millis(15000);
const TAILSCALE_PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const MAX_CLI_OUTPUT_BYTES: usize = 512 * 1024;
const TAILSCALE_BIN_ENV: &str = "AFDESK_TAILSCALE_BIN";
const TAILSCALE_OWNER_FILE: &str = "tailscale-serve-owner.json";
pub const TAILSCALE_DESIRED_FILE: &str = "tailscale-serve-desired.json";
const DEFAULT_SERVE_PATH: &str = "/";
const MAX_FOREGROUND_DEPTH: usize = 8;
static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static ACTIVE_GENERATION_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleLastError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleProbeResult {
    pub available: bool,
    pub installed: bool,
    pub running: bool,
    pub connected: bool,
    pub backend_state: String,
    pub dns_name: Option<String>,
    pub magic_dns_name: Option<String>,
    pub host: Option<String>,
    pub tailscale_ips: Vec<String>,
    pub tailscale_ipv4: Option<String>,
    pub tailnet_name: Option<String>,
    pub https_serve_enabled: bool,
    pub peer_count: u32,
    pub online_peer_count: u32,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleStatus {
    pub feature_enabled: bool,
    pub enabled: bool,
    pub available: bool,
    pub ok: bool,
    pub state: &'static str,
    pub host: Option<String>,
    pub magic_dns_name: Option<String>,
    pub dns_name: Option<String>,
    pub base_url: Option<String>,
    pub serve_port: u16,
    pub ts_ingress_port: Option<u16>,
    pub tailscale_ips: Vec<String>,
    pub https_serve_enabled: bool,
    pub paired_device_count: u32,
    pub last_error: Option<TailscaleLastError>,
}

#[derive(Debug, Clone)]
pub struct TailscaleServeError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl TailscaleServeError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn not_installed() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_not_installed",
            "Tailscale CLI is not installed on this machine.",
        )
    }

    pub fn not_running(state: &str) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_not_running",
            format!("Tailscale daemon is not running (state: {state})."),
        )
    }

    pub fn magicdns_missing() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_magicdns_missing",
            "Tailscale MagicDNS is not enabled. Enable MagicDNS in Tailscale Admin → DNS.",
        )
    }

    pub fn https_disabled() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_https_disabled",
            "Tailscale HTTPS certificates are disabled on this tailnet. Enable them in Tailscale Admin → DNS → Enable HTTPS Certificates, then retry.",
        )
    }

    pub fn route_in_use(serve_port: u16) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_route_in_use",
            format!("Tailscale Serve port {serve_port} is already owned by another live service."),
        )
    }

    pub fn status_unreadable(serve_port: u16) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_status_unreadable",
            format!("Tailscale Serve status for port {serve_port} could not be parsed safely."),
        )
    }

    pub fn funnel_enabled(serve_port: u16) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_funnel_enabled",
            format!(
                "Tailscale Funnel is enabled for port {serve_port}; public inbound exposure is disallowed."
            ),
        )
    }

    pub fn host_mode_blocked(mode: HostMode) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "tailscale_host_mode_blocked",
            format!(
                "Tailscale Serve cannot be enabled while host mode is {}.",
                mode.as_str()
            ),
        )
    }

    fn from_unavailable_probe(code: &str, message: Option<&str>) -> Self {
        let msg = message
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Tailscale status is unavailable.")
            .to_string();
        match code {
            "tailscale_timeout" => {
                Self::new(StatusCode::SERVICE_UNAVAILABLE, "tailscale_timeout", msg)
            }
            "tailscale_status_failed" => {
                Self::new(StatusCode::BAD_GATEWAY, "tailscale_status_failed", msg)
            }
            "tailscale_status_invalid" => {
                Self::new(StatusCode::BAD_GATEWAY, "tailscale_status_invalid", msg)
            }
            "tailscale_needs_login" => {
                Self::new(StatusCode::CONFLICT, "tailscale_needs_login", msg)
            }
            "tailscale_not_installed" => Self::not_installed(),
            "tailscale_not_running" => {
                Self::new(StatusCode::CONFLICT, "tailscale_not_running", msg)
            }
            _ => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "tailscale_unavailable",
                msg,
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct TailscaleServeOwner {
    host: String,
    serve_port: u16,
    path: String,
    ingress_port: u16,
    pid: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleServeDesiredState {
    pub desired: bool,
    #[serde(default = "default_serve_port")]
    pub serve_port: u16,
}

fn default_serve_port() -> u16 {
    DEFAULT_TAILSCALE_SERVE_PORT
}

#[derive(Debug, Clone)]
pub struct ActiveServeSnapshot {
    pub host: String,
    pub magic_dns_host: String,
    pub base_url: String,
    pub serve_port: u16,
    pub ingress_port: u16,
}

#[derive(Debug, Clone)]
struct RuntimeActiveSnapshot {
    generation: u64,
    magic_dns_host: String,
    expected_host: String,
    base_url: String,
    serve_port: u16,
    ingress_port: u16,
    tailscale_ips: Vec<String>,
    task_finished: bool,
}

struct ActiveServeHandle {
    generation: u64,
    magic_dns_host: String,
    expected_host: String,
    base_url: String,
    serve_port: u16,
    ingress_port: u16,
    tailscale_ips: Vec<String>,
    stop_tx: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ActiveServeHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        self.task.abort();
    }
}

#[derive(Default)]
struct ServeRuntime {
    active: Option<ActiveServeHandle>,
    last_error: Option<TailscaleLastError>,
    last_error_serve_port: Option<u16>,
}

pub struct TailscaleServeManager {
    data_dir: Option<PathBuf>,
    transition_lock: AsyncMutex<()>,
    runtime: StdMutex<ServeRuntime>,
    test_bin: StdMutex<Option<PathBuf>>,
    #[cfg(test)]
    test_serve_timeout: StdMutex<Option<Duration>>,
}

impl Default for TailscaleServeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TailscaleServeManager {
    pub fn new() -> Self {
        Self::with_data_dir(None)
    }

    pub fn with_data_dir(data_dir: Option<PathBuf>) -> Self {
        Self {
            data_dir,
            transition_lock: AsyncMutex::new(()),
            runtime: StdMutex::new(ServeRuntime::default()),
            test_bin: StdMutex::new(None),
            #[cfg(test)]
            test_serve_timeout: StdMutex::new(None),
        }
    }

    pub fn set_test_binary(&self, bin: Option<PathBuf>) {
        if let Ok(mut guard) = self.test_bin.lock() {
            *guard = bin;
        }
    }

    #[cfg(test)]
    fn set_test_serve_timeout(&self, timeout: Option<Duration>) {
        if let Ok(mut guard) = self.test_serve_timeout.lock() {
            *guard = timeout;
        }
    }

    fn serve_timeout(&self) -> Duration {
        #[cfg(test)]
        if let Ok(guard) = self.test_serve_timeout.lock()
            && let Some(timeout) = *guard
        {
            return timeout;
        }
        TAILSCALE_SERVE_TIMEOUT
    }

    fn resolve_bin(&self) -> Option<PathBuf> {
        if let Ok(guard) = self.test_bin.lock()
            && let Some(ref path) = *guard
        {
            return is_executable_file(path).then(|| path.clone());
        }
        discover_tailscale_bin()
    }

    fn owner_file_path(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join(TAILSCALE_OWNER_FILE))
    }

    pub fn desired_file_path(&self) -> Option<PathBuf> {
        self.data_dir
            .as_ref()
            .map(|d| d.join(TAILSCALE_DESIRED_FILE))
    }

    pub fn read_desired_state(&self) -> Option<TailscaleServeDesiredState> {
        let path = self.desired_file_path()?;
        let raw = fs::read_to_string(path).ok()?;
        let mut parsed = serde_json::from_str::<TailscaleServeDesiredState>(&raw).ok()?;
        if parsed.serve_port == 0 {
            parsed.serve_port = DEFAULT_TAILSCALE_SERVE_PORT;
        }
        Some(parsed)
    }

    pub fn ensure_desired_if_absent(&self, serve_port: u16) -> bool {
        let Some(path) = self.desired_file_path() else {
            return false;
        };
        if !matches!(fs::symlink_metadata(&path), Err(err) if err.kind() == ErrorKind::NotFound) {
            return false;
        }
        let port = if serve_port == 0 {
            DEFAULT_TAILSCALE_SERVE_PORT
        } else {
            serve_port
        };
        self.write_desired_state(TailscaleServeDesiredState {
            desired: true,
            serve_port: port,
        })
        .is_ok()
    }

    fn write_desired_state(
        &self,
        state: TailscaleServeDesiredState,
    ) -> Result<(), TailscaleServeError> {
        let Some(path) = self.desired_file_path() else {
            return Ok(());
        };
        write_json_atomic_durable(&path, &state, true).map_err(|err| {
            TailscaleServeError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "tailscale_desired_persist_failed",
                format!("Failed to persist Tailscale Serve desired state: {err}"),
            )
        })
    }

    fn read_owner_file(&self) -> Option<TailscaleServeOwner> {
        let path = self.owner_file_path()?;
        let raw = fs::read_to_string(path).ok()?;
        let mut owner = serde_json::from_str::<TailscaleServeOwner>(&raw).ok()?;
        owner.host = normalize_magic_dns_host(&owner.host);
        owner.path = normalize_serve_path(&owner.path);
        if owner.host.is_empty() || owner.serve_port == 0 || owner.ingress_port == 0 {
            return None;
        }
        Some(owner)
    }

    fn write_owner_file(&self, owner: &TailscaleServeOwner) -> std::io::Result<()> {
        let Some(path) = self.owner_file_path() else {
            return Ok(());
        };
        write_json_atomic_durable(&path, owner, true)
    }

    fn remove_owner_file_if_matches(&self, serve_port: u16, ingress_port: u16) {
        let Some(path) = self.owner_file_path() else {
            return;
        };
        if let Some(existing) = self.read_owner_file()
            && (existing.serve_port != serve_port || existing.ingress_port != ingress_port)
        {
            return;
        }
        let _ = fs::remove_file(path);
    }

    fn is_owner_active(&self, owner: &TailscaleServeOwner) -> bool {
        self.runtime.lock().ok().is_some_and(|guard| {
            guard.active.as_ref().is_some_and(|a| {
                !a.task.is_finished()
                    && a.serve_port == owner.serve_port
                    && a.ingress_port == owner.ingress_port
                    && owner.pid == std::process::id()
            })
        })
    }

    fn snapshot_active(&self) -> Option<RuntimeActiveSnapshot> {
        self.runtime.lock().ok().and_then(|guard| {
            guard.active.as_ref().map(|a| RuntimeActiveSnapshot {
                generation: a.generation,
                magic_dns_host: a.magic_dns_host.clone(),
                expected_host: a.expected_host.clone(),
                base_url: a.base_url.clone(),
                serve_port: a.serve_port,
                ingress_port: a.ingress_port,
                tailscale_ips: a.tailscale_ips.clone(),
                task_finished: a.task.is_finished(),
            })
        })
    }

    fn drop_stale_active_if_generation(&self, generation: u64) -> Option<ActiveServeHandle> {
        self.runtime.lock().ok().and_then(|mut guard| {
            if guard
                .active
                .as_ref()
                .is_some_and(|a| a.generation == generation)
            {
                guard.active.take()
            } else {
                None
            }
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.runtime.lock().ok().is_some_and(|g| g.active.is_some())
    }

    pub fn active_ingress_port(&self) -> Option<u16> {
        self.runtime
            .lock()
            .ok()
            .and_then(|g| g.active.as_ref().map(|a| a.ingress_port))
    }

    pub fn active_host(&self) -> Option<String> {
        self.runtime
            .lock()
            .ok()
            .and_then(|g| g.active.as_ref().map(|a| a.expected_host.clone()))
    }

    pub fn active_base_url(&self) -> Option<String> {
        self.runtime
            .lock()
            .ok()
            .and_then(|g| g.active.as_ref().map(|a| a.base_url.clone()))
    }

    pub fn active_dns_name(&self) -> Option<String> {
        self.runtime
            .lock()
            .ok()
            .and_then(|g| g.active.as_ref().map(|a| a.magic_dns_host.clone()))
    }

    pub fn active_magic_dns_host(&self) -> Option<String> {
        self.active_dns_name()
    }

    pub fn last_error_code(&self) -> Option<String> {
        self.runtime
            .lock()
            .ok()
            .and_then(|g| g.last_error.as_ref().map(|e| e.code.clone()))
    }

    pub async fn reconcile_stale_route(&self) {
        self.reconcile_stale_route_with_migration(false).await;
    }

    pub async fn reconcile_stale_route_with_migration(&self, migrate_missing_desired: bool) {
        let _guard = self.transition_lock.lock().await;
        let Some(owner) = self.read_owner_file() else {
            return;
        };
        if self.is_owner_active(&owner) {
            return;
        }
        let Some(bin) = self.resolve_bin() else {
            return;
        };
        let _ = self
            .reconcile_stale_owner(&bin, &owner, migrate_missing_desired)
            .await;
    }

    async fn reconcile_stale_owner(
        &self,
        bin: &Path,
        owner: &TailscaleServeOwner,
        migrate_missing_desired: bool,
    ) -> Result<(), TailscaleServeError> {
        let holder = check_serve_root_holder_raw(
            bin,
            &owner.host,
            owner.serve_port,
            &owner.path,
            Some(owner.ingress_port),
        )
        .await;
        match holder {
            ServeRootHolder::None | ServeRootHolder::Other | ServeRootHolder::Dead => {
                self.remove_owner_file_if_matches(owner.serve_port, owner.ingress_port);
                Ok(())
            }
            ServeRootHolder::Funnel => Err(TailscaleServeError::funnel_enabled(owner.serve_port)),
            ServeRootHolder::Unreadable => Err(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_disable_serve_failed",
                "Failed to verify Tailscale Serve route ownership before teardown.",
            )),
            ServeRootHolder::Ours => {
                if migrate_missing_desired {
                    let _ = self.ensure_desired_if_absent(owner.serve_port);
                }
                remove_serve_route_at_path(bin, owner.serve_port, &owner.path).await?;
                let after = check_serve_root_holder_raw(
                    bin,
                    &owner.host,
                    owner.serve_port,
                    &owner.path,
                    Some(owner.ingress_port),
                )
                .await;
                if matches!(after, ServeRootHolder::Ours | ServeRootHolder::Unreadable) {
                    Err(TailscaleServeError::new(
                        StatusCode::BAD_GATEWAY,
                        "tailscale_disable_serve_failed",
                        "Tailscale Serve route remained active or unreadable after teardown.",
                    ))
                } else {
                    self.remove_owner_file_if_matches(owner.serve_port, owner.ingress_port);
                    Ok(())
                }
            }
        }
    }

    async fn check_serve_root_holder(
        &self,
        bin: &Path,
        magic_dns_host: &str,
        serve_port: u16,
        our_ingress_port: Option<u16>,
    ) -> Result<ServeRootHolder, TailscaleServeError> {
        if let Some(owner) = self.read_owner_file()
            && !self.is_owner_active(&owner)
        {
            self.reconcile_stale_owner(bin, &owner, false).await?;
        }
        Ok(check_serve_root_holder_raw(
            bin,
            magic_dns_host,
            serve_port,
            DEFAULT_SERVE_PATH,
            our_ingress_port,
        )
        .await)
    }

    pub async fn verified_active_snapshot(&self) -> Option<ActiveServeSnapshot> {
        let snap = self.snapshot_active()?;
        if snap.task_finished {
            let _ = self.drop_stale_active_if_generation(snap.generation);
            return None;
        }
        let bin = self.resolve_bin()?;
        let probe = self.probe().await;
        if !probe.running {
            if probe.backend_state != "Unavailable" {
                let _ = self.drop_stale_active_if_generation(snap.generation);
            }
            return None;
        }
        let holder = check_serve_root_holder_raw(
            &bin,
            &snap.magic_dns_host,
            snap.serve_port,
            DEFAULT_SERVE_PATH,
            Some(snap.ingress_port),
        )
        .await;
        if holder != ServeRootHolder::Ours {
            if holder == ServeRootHolder::Unreadable {
                return None;
            }
            let _ = self.drop_stale_active_if_generation(snap.generation);
            if matches!(
                holder,
                ServeRootHolder::None | ServeRootHolder::Other | ServeRootHolder::Dead
            ) {
                self.remove_owner_file_if_matches(snap.serve_port, snap.ingress_port);
            }
            if holder == ServeRootHolder::Funnel {
                let err = TailscaleServeError::funnel_enabled(snap.serve_port);
                if let Ok(mut guard) = self.runtime.lock() {
                    guard.last_error = Some(TailscaleLastError {
                        code: err.code.to_string(),
                        message: err.message,
                    });
                    guard.last_error_serve_port = Some(snap.serve_port);
                }
            }
            return None;
        }
        let still_same = self.runtime.lock().ok().is_some_and(|guard| {
            guard
                .active
                .as_ref()
                .is_some_and(|a| a.generation == snap.generation && !a.task.is_finished())
        });
        if !still_same {
            return None;
        }
        Some(ActiveServeSnapshot {
            host: snap.expected_host,
            magic_dns_host: snap.magic_dns_host,
            base_url: snap.base_url,
            serve_port: snap.serve_port,
            ingress_port: snap.ingress_port,
        })
    }

    pub async fn verify_pair_exchange_safe(
        &self,
        target_host: Option<&str>,
    ) -> Result<(), TailscaleServeError> {
        let snap_opt = self.snapshot_active().filter(|snap| {
            if snap.task_finished {
                let _ = self.drop_stale_active_if_generation(snap.generation);
                false
            } else {
                true
            }
        });

        let (magic_dns_host, serve_port, our_ingress_port, active_generation, is_mismatched_target) =
            if let Some(raw_host) = target_host {
                let (req_host, req_port) = parse_tailscale_host_and_port(raw_host);
                if let Some(ref snap) = snap_opt
                    && normalize_magic_dns_host(&snap.magic_dns_host) == req_host
                    && snap.serve_port == req_port
                {
                    (
                        snap.magic_dns_host.clone(),
                        snap.serve_port,
                        Some(snap.ingress_port),
                        Some((snap.generation, snap.ingress_port)),
                        false,
                    )
                } else {
                    (req_host, req_port, None, None, true)
                }
            } else if let Some(ref snap) = snap_opt {
                (
                    snap.magic_dns_host.clone(),
                    snap.serve_port,
                    Some(snap.ingress_port),
                    Some((snap.generation, snap.ingress_port)),
                    false,
                )
            } else {
                return Ok(());
            };

        let Some(bin) = self.resolve_bin() else {
            return Err(TailscaleServeError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "tailscale_unavailable",
                "Remote HTTPS CLI is unavailable to verify pairing boundary.",
            ));
        };

        let probe = self.probe().await;
        if !probe.running {
            if probe.backend_state != "Unavailable"
                && let Some((generation, _)) = active_generation
            {
                let _ = self.drop_stale_active_if_generation(generation);
            }
            if probe.backend_state == "Unavailable" {
                return Err(TailscaleServeError::new(
                    StatusCode::BAD_GATEWAY,
                    "tailscale_status_unreadable",
                    "Remote HTTPS status could not be verified before pairing exchange.",
                ));
            }
            return Err(TailscaleServeError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "tailscale_unavailable",
                "Remote HTTPS daemon is not running.",
            ));
        }

        let holder = check_serve_root_holder_raw(
            &bin,
            &magic_dns_host,
            serve_port,
            DEFAULT_SERVE_PATH,
            our_ingress_port,
        )
        .await;

        if is_mismatched_target {
            return match holder {
                ServeRootHolder::Funnel => {
                    if snap_opt.is_none() {
                        let err = TailscaleServeError::funnel_enabled(serve_port);
                        if let Ok(mut guard) = self.runtime.lock() {
                            guard.last_error = Some(TailscaleLastError {
                                code: err.code.to_string(),
                                message: err.message.clone(),
                            });
                            guard.last_error_serve_port = Some(serve_port);
                        }
                        Err(err)
                    } else {
                        Err(TailscaleServeError::funnel_enabled(serve_port))
                    }
                }
                ServeRootHolder::Unreadable => Err(TailscaleServeError::new(
                    StatusCode::BAD_GATEWAY,
                    "tailscale_status_unreadable",
                    "Remote HTTPS Serve status could not be verified before pairing exchange.",
                )),
                ServeRootHolder::Ours
                | ServeRootHolder::None
                | ServeRootHolder::Other
                | ServeRootHolder::Dead => Err(TailscaleServeError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "tailscale_unavailable",
                    "Remote HTTPS pairing target is no longer active.",
                )),
            };
        }

        match holder {
            ServeRootHolder::Ours => {
                if let Some((generation, _)) = active_generation {
                    let still_same = self.runtime.lock().ok().is_some_and(|guard| {
                        guard
                            .active
                            .as_ref()
                            .is_some_and(|a| a.generation == generation && !a.task.is_finished())
                    });
                    if still_same {
                        return Ok(());
                    }
                }
                if target_host.is_some() {
                    Err(TailscaleServeError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "tailscale_unavailable",
                        "Remote HTTPS Serve ingress is no longer active.",
                    ))
                } else {
                    Ok(())
                }
            }
            ServeRootHolder::Funnel => {
                if let Some((generation, _)) = active_generation {
                    let _ = self.drop_stale_active_if_generation(generation);
                }
                let err = TailscaleServeError::funnel_enabled(serve_port);
                if let Ok(mut guard) = self.runtime.lock() {
                    guard.last_error = Some(TailscaleLastError {
                        code: err.code.to_string(),
                        message: err.message.clone(),
                    });
                    guard.last_error_serve_port = Some(serve_port);
                }
                Err(err)
            }
            ServeRootHolder::Unreadable => Err(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_status_unreadable",
                "Remote HTTPS Serve status could not be verified before pairing exchange.",
            )),
            ServeRootHolder::None | ServeRootHolder::Other | ServeRootHolder::Dead => {
                if let Some((generation, ingress_port)) = active_generation {
                    let _ = self.drop_stale_active_if_generation(generation);
                    self.remove_owner_file_if_matches(serve_port, ingress_port);
                }
                if target_host.is_some() {
                    Err(TailscaleServeError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "tailscale_unavailable",
                        "Remote HTTPS Serve ingress is no longer active.",
                    ))
                } else {
                    Ok(())
                }
            }
        }
    }

    pub async fn probe(&self) -> TailscaleProbeResult {
        let Some(bin) = self.resolve_bin() else {
            return unconfigured_probe(
                false,
                "NotInstalled",
                "tailscale_not_installed",
                "Tailscale CLI is not installed on this machine.",
            );
        };
        let first = self.probe_once(&bin).await;
        if first.backend_state == "Unavailable" {
            tokio::time::sleep(Duration::from_millis(300)).await;
            return self.probe_once(&bin).await;
        }
        first
    }

    async fn probe_once(&self, bin: &Path) -> TailscaleProbeResult {
        let out =
            run_tailscale_command(bin, &["status", "--json"], TAILSCALE_COMMAND_TIMEOUT).await;
        match out {
            Ok(cmd) if cmd.timed_out => unconfigured_probe(
                true,
                "Unavailable",
                "tailscale_timeout",
                "Tailscale status check timed out.",
            ),
            Ok(cmd) if cmd.exit_code != Some(0) => {
                let diag_source = if cmd.stderr.trim().is_empty() {
                    &cmd.stdout
                } else {
                    &cmd.stderr
                };
                let diag = classify_stderr(diag_source);
                let (code, backend_state, msg) = match diag {
                    StderrDiag::NotLoggedIn => (
                        "tailscale_needs_login",
                        "NeedsLogin",
                        "Tailscale requires sign-in on this machine.".to_string(),
                    ),
                    StderrDiag::NotRunning => (
                        "tailscale_not_running",
                        "Stopped",
                        "Tailscale daemon is not running.".to_string(),
                    ),
                    _ => {
                        let msg = match format_cli_diagnostic(&cmd.stderr, &cmd.stdout) {
                            Some(detail) => format!("Failed to query Tailscale status: {detail}"),
                            None => "Failed to query Tailscale status.".to_string(),
                        };
                        ("tailscale_status_failed", "Unavailable", msg)
                    }
                };
                unconfigured_probe(true, backend_state, code, msg)
            }
            Ok(cmd) => {
                let mut probe = parse_status_json(&cmd.stdout);
                if probe.error_code.as_deref() == Some("tailscale_status_invalid")
                    && summarize_cli_diagnostic(&cmd.stderr).is_some()
                    && let Some(detail) = format_cli_diagnostic(&cmd.stdout, &cmd.stderr)
                {
                    let msg = format!("Tailscale status returned unreadable JSON: {detail}");
                    probe.error_message = Some(msg.clone());
                    probe.error = Some(msg);
                }
                probe
            }
            Err(err) => {
                if err.kind() == std::io::ErrorKind::NotFound {
                    unconfigured_probe(
                        false,
                        "NotInstalled",
                        "tailscale_not_installed",
                        "Tailscale CLI is not installed on this machine.",
                    )
                } else {
                    unconfigured_probe(
                        true,
                        "Unavailable",
                        "tailscale_status_failed",
                        format!("Failed to run Tailscale CLI: {err}"),
                    )
                }
            }
        }
    }

    async fn poll_until_running(
        &self,
        mut probe: TailscaleProbeResult,
        sleep_before_first: bool,
    ) -> TailscaleProbeResult {
        for attempt in 0..5 {
            if attempt > 0 || sleep_before_first {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            probe = self.probe().await;
            if probe.running {
                break;
            }
        }
        probe
    }

    pub async fn status(
        &self,
        paired_device_count: u32,
        has_active_pairing: bool,
    ) -> TailscaleStatus {
        let mut cached_probe: Option<TailscaleProbeResult> = None;

        if let Some(snap) = self.snapshot_active() {
            let probe = self.probe().await;
            let bin_opt = self.resolve_bin();
            let holder = if !snap.task_finished && probe.running {
                match bin_opt.as_deref() {
                    Some(bin) => {
                        check_serve_root_holder_raw(
                            bin,
                            &snap.magic_dns_host,
                            snap.serve_port,
                            DEFAULT_SERVE_PATH,
                            Some(snap.ingress_port),
                        )
                        .await
                    }
                    None => ServeRootHolder::Unreadable,
                }
            } else {
                ServeRootHolder::Unreadable
            };

            if !snap.task_finished && probe.running && holder == ServeRootHolder::Ours {
                let (still_active, last_error) = self
                    .runtime
                    .lock()
                    .ok()
                    .map(|mut guard| {
                        let same = guard
                            .active
                            .as_ref()
                            .is_some_and(|a| a.generation == snap.generation);
                        if same {
                            guard.last_error = None;
                            guard.last_error_serve_port = None;
                        }
                        (same, guard.last_error.clone())
                    })
                    .unwrap_or((false, None));
                if still_active {
                    let state = if has_active_pairing {
                        "pairing_open"
                    } else if paired_device_count > 0 {
                        "paired_active"
                    } else {
                        "serve_ready"
                    };
                    return TailscaleStatus {
                        feature_enabled: true,
                        enabled: true,
                        available: true,
                        ok: true,
                        state,
                        host: Some(snap.expected_host),
                        magic_dns_name: Some(snap.magic_dns_host.clone()),
                        dns_name: Some(snap.magic_dns_host),
                        base_url: Some(snap.base_url),
                        serve_port: snap.serve_port,
                        ts_ingress_port: Some(snap.ingress_port),
                        tailscale_ips: snap.tailscale_ips,
                        https_serve_enabled: true,
                        paired_device_count,
                        last_error,
                    };
                }
            } else if !snap.task_finished
                && holder == ServeRootHolder::Unreadable
                && (probe.running || probe.backend_state == "Unavailable")
            {
                let transient_error = if probe.running {
                    let err = TailscaleServeError::status_unreadable(snap.serve_port);
                    TailscaleLastError {
                        code: err.code.to_string(),
                        message: err.message,
                    }
                } else {
                    TailscaleLastError {
                        code: probe
                            .error_code
                            .clone()
                            .unwrap_or_else(|| "tailscale_status_failed".to_string()),
                        message: probe.error_message.clone().unwrap_or_else(|| {
                            "Tailscale status check failed transiently.".to_string()
                        }),
                    }
                };
                let (still_active, last_error) = self
                    .runtime
                    .lock()
                    .ok()
                    .map(|mut guard| {
                        let same = guard
                            .active
                            .as_ref()
                            .is_some_and(|a| a.generation == snap.generation);
                        if same {
                            guard.last_error = Some(transient_error.clone());
                            guard.last_error_serve_port = Some(snap.serve_port);
                        }
                        (same, guard.last_error.clone())
                    })
                    .unwrap_or((false, None));
                if still_active {
                    return TailscaleStatus {
                        feature_enabled: true,
                        enabled: true,
                        available: probe.available,
                        ok: true,
                        state: "degraded",
                        host: Some(snap.expected_host),
                        magic_dns_name: Some(snap.magic_dns_host.clone()),
                        dns_name: Some(snap.magic_dns_host),
                        base_url: Some(snap.base_url),
                        serve_port: snap.serve_port,
                        ts_ingress_port: Some(snap.ingress_port),
                        tailscale_ips: snap.tailscale_ips,
                        https_serve_enabled: true,
                        paired_device_count,
                        last_error,
                    };
                }
            } else {
                let _ = self.drop_stale_active_if_generation(snap.generation);
                if matches!(
                    holder,
                    ServeRootHolder::None | ServeRootHolder::Other | ServeRootHolder::Dead
                ) {
                    self.remove_owner_file_if_matches(snap.serve_port, snap.ingress_port);
                }
                if holder == ServeRootHolder::Funnel {
                    let err = TailscaleServeError::funnel_enabled(snap.serve_port);
                    if let Ok(mut guard) = self.runtime.lock() {
                        guard.last_error = Some(TailscaleLastError {
                            code: err.code.to_string(),
                            message: err.message,
                        });
                        guard.last_error_serve_port = Some(snap.serve_port);
                    }
                }
                cached_probe = Some(probe);
            }
        }

        let reconciled_stale = if let Ok(_tlock) = self.transition_lock.try_lock() {
            if !self.is_enabled()
                && let Some(owner) = self.read_owner_file()
                && !self.is_owner_active(&owner)
                && let Some(bin) = self.resolve_bin()
            {
                match self.reconcile_stale_owner(&bin, &owner, false).await {
                    Ok(()) => true,
                    Err(err) => {
                        if err.code == "tailscale_funnel_enabled"
                            && let Ok(mut guard) = self.runtime.lock()
                        {
                            guard.last_error = Some(TailscaleLastError {
                                code: err.code.to_string(),
                                message: err.message,
                            });
                            guard.last_error_serve_port = Some(owner.serve_port);
                        }
                        false
                    }
                }
            } else {
                false
            }
        } else {
            false
        };

        let probe = match cached_probe {
            Some(p) => p,
            None => self.probe().await,
        };

        let (err_code_opt, err_serve_port) = self
            .runtime
            .lock()
            .ok()
            .map(|g| {
                (
                    g.last_error.as_ref().map(|e| e.code.clone()),
                    g.last_error_serve_port,
                )
            })
            .unwrap_or((None, None));

        let mut clear_error = false;
        if let Some(ref code) = err_code_opt {
            if is_error_resolved_by_probe(code, &probe) {
                clear_error = true;
            } else if matches!(
                code.as_str(),
                "tailscale_route_in_use"
                    | "tailscale_funnel_enabled"
                    | "tailscale_status_unreadable"
            ) {
                if probe.running
                    && let (Some(bin), Some(magic_dns_host)) =
                        (self.resolve_bin(), probe.dns_name.as_deref())
                {
                    let check_port = err_serve_port.unwrap_or(DEFAULT_TAILSCALE_SERVE_PORT);
                    let holder = check_serve_root_holder_raw(
                        &bin,
                        magic_dns_host,
                        check_port,
                        DEFAULT_SERVE_PATH,
                        None,
                    )
                    .await;
                    if matches!(
                        holder,
                        ServeRootHolder::None | ServeRootHolder::Dead | ServeRootHolder::Ours
                    ) {
                        clear_error = true;
                    }
                }
            } else if code == "tailscale_disable_serve_failed"
                && (reconciled_stale || (probe.running && self.read_owner_file().is_none()))
            {
                clear_error = true;
            }
        }

        let last_error = self.runtime.lock().ok().and_then(|mut g| {
            if clear_error && g.last_error.as_ref().map(|e| &e.code) == err_code_opt.as_ref() {
                g.last_error = None;
                g.last_error_serve_port = None;
            }
            g.last_error.clone()
        });

        TailscaleStatus {
            feature_enabled: true,
            enabled: false,
            available: probe.available,
            ok: true,
            state: "disabled",
            host: probe.host,
            magic_dns_name: probe.magic_dns_name,
            dns_name: probe.dns_name,
            base_url: None,
            serve_port: DEFAULT_TAILSCALE_SERVE_PORT,
            ts_ingress_port: None,
            tailscale_ips: probe.tailscale_ips,
            https_serve_enabled: probe.https_serve_enabled,
            paired_device_count,
            last_error,
        }
    }

    pub async fn enable(
        &self,
        server_state: Arc<ServerState>,
        serve_port: u16,
        paired_device_count: u32,
    ) -> Result<TailscaleStatus, TailscaleServeError> {
        let _guard = self.transition_lock.lock().await;
        let host_mode = server_state.host_state.current_mode();
        if !matches!(host_mode, HostMode::Normal | HostMode::BootHold) {
            return Err(TailscaleServeError::host_mode_blocked(host_mode));
        }
        if serve_port == 0 {
            return Err(TailscaleServeError::new(
                StatusCode::BAD_REQUEST,
                "invalid_serve_port",
                "servePort must be between 1 and 65535.",
            ));
        }

        if let Some(snap) = self.snapshot_active()
            && snap.serve_port == serve_port
            && !snap.task_finished
            && let Some(bin) = self.resolve_bin()
        {
            let probe = self.probe().await;
            if probe.running
                && check_serve_root_holder_raw(
                    &bin,
                    &snap.magic_dns_host,
                    snap.serve_port,
                    DEFAULT_SERVE_PATH,
                    Some(snap.ingress_port),
                )
                .await
                    == ServeRootHolder::Ours
            {
                if let Err(err) = self.write_desired_state(TailscaleServeDesiredState {
                    desired: true,
                    serve_port: snap.serve_port,
                }) {
                    let _ = self.teardown_active().await;
                    if let Ok(mut guard) = self.runtime.lock() {
                        guard.last_error = Some(TailscaleLastError {
                            code: err.code.to_string(),
                            message: err.message.clone(),
                        });
                        guard.last_error_serve_port = Some(snap.serve_port);
                    }
                    return Err(err);
                }
                if let Ok(mut guard) = self.runtime.lock() {
                    guard.last_error = None;
                    guard.last_error_serve_port = None;
                }
                let state = if paired_device_count > 0 {
                    "paired_active"
                } else {
                    "serve_ready"
                };
                return Ok(TailscaleStatus {
                    feature_enabled: true,
                    enabled: true,
                    available: true,
                    ok: true,
                    state,
                    host: Some(snap.expected_host),
                    magic_dns_name: Some(snap.magic_dns_host.clone()),
                    dns_name: Some(snap.magic_dns_host),
                    base_url: Some(snap.base_url),
                    serve_port: snap.serve_port,
                    ts_ingress_port: Some(snap.ingress_port),
                    tailscale_ips: snap.tailscale_ips,
                    https_serve_enabled: true,
                    paired_device_count,
                    last_error: None,
                });
            }
        }

        if self.is_enabled()
            && let Some(err) = self.teardown_active().await
        {
            if let Ok(mut guard) = self.runtime.lock() {
                guard.last_error = Some(TailscaleLastError {
                    code: err.code.to_string(),
                    message: err.message.clone(),
                });
                guard.last_error_serve_port = Some(serve_port);
            }
            return Err(err);
        }

        let res = self
            .enable_inner(server_state, serve_port, paired_device_count)
            .await;
        match res {
            Ok(status) => {
                if let Err(err) = self.write_desired_state(TailscaleServeDesiredState {
                    desired: true,
                    serve_port,
                }) {
                    let _ = self.teardown_active().await;
                    if let Ok(mut guard) = self.runtime.lock() {
                        guard.last_error = Some(TailscaleLastError {
                            code: err.code.to_string(),
                            message: err.message.clone(),
                        });
                        guard.last_error_serve_port = Some(serve_port);
                    }
                    return Err(err);
                }
                Ok(status)
            }
            Err(err) => {
                if let Ok(mut guard) = self.runtime.lock() {
                    guard.last_error = Some(TailscaleLastError {
                        code: err.code.to_string(),
                        message: err.message.clone(),
                    });
                    guard.last_error_serve_port = Some(serve_port);
                }
                Err(err)
            }
        }
    }

    async fn enable_inner(
        &self,
        server_state: Arc<ServerState>,
        serve_port: u16,
        paired_device_count: u32,
    ) -> Result<TailscaleStatus, TailscaleServeError> {
        let Some(bin) = self.resolve_bin() else {
            return Err(TailscaleServeError::not_installed());
        };
        let mut probe = self.probe().await;
        if probe.available && probe.backend_state == "NeedsLogin" {
            return Err(TailscaleServeError::new(
                StatusCode::CONFLICT,
                "tailscale_needs_login",
                "Tailscale requires sign-in on this machine.",
            ));
        }
        if probe.available && probe.backend_state == "Stopped" {
            if let Ok(cmd) = run_tailscale_command(&bin, &["up"], TAILSCALE_SERVE_TIMEOUT).await
                && !cmd.timed_out
                && cmd.exit_code == Some(0)
            {
                probe = self.poll_until_running(probe, false).await;
            }
        } else if probe.available && probe.backend_state == "Starting" {
            probe = self.poll_until_running(probe, true).await;
        }
        if !probe.available {
            return Err(TailscaleServeError::not_installed());
        }
        if !probe.running {
            if probe.backend_state == "Unavailable"
                && let Some(code) = probe.error_code.as_deref()
            {
                return Err(TailscaleServeError::from_unavailable_probe(
                    code,
                    probe.error_message.as_deref(),
                ));
            }
            return Err(TailscaleServeError::not_running(&probe.backend_state));
        }
        let Some(magic_dns_host) = probe.dns_name.clone().filter(|s| !s.is_empty()) else {
            return Err(TailscaleServeError::magicdns_missing());
        };
        if !probe.https_serve_enabled {
            return Err(TailscaleServeError::https_disabled());
        }

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|err| {
            TailscaleServeError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "tailscale_ingress_bind_failed",
                format!("Failed to bind dedicated loopback listener: {err}"),
            )
        })?;
        let ingress_port = listener
            .local_addr()
            .map_err(|err| {
                TailscaleServeError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "tailscale_ingress_bind_failed",
                    format!("Failed to inspect dedicated loopback listener port: {err}"),
                )
            })?
            .port();

        let holder = self
            .check_serve_root_holder(&bin, &magic_dns_host, serve_port, Some(ingress_port))
            .await?;
        match holder {
            ServeRootHolder::Funnel => return Err(TailscaleServeError::funnel_enabled(serve_port)),
            ServeRootHolder::Other => return Err(TailscaleServeError::route_in_use(serve_port)),
            ServeRootHolder::Unreadable => {
                return Err(TailscaleServeError::status_unreadable(serve_port));
            }
            ServeRootHolder::None | ServeRootHolder::Ours | ServeRootHolder::Dead => {}
        }

        let owner = TailscaleServeOwner {
            host: normalize_magic_dns_host(&magic_dns_host),
            serve_port,
            path: DEFAULT_SERVE_PATH.to_string(),
            ingress_port,
            pid: std::process::id(),
        };
        if let Err(err) = self.write_owner_file(&owner) {
            return Err(TailscaleServeError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "tailscale_owner_persist_failed",
                format!("Failed to persist Tailscale Serve owner metadata: {err}"),
            ));
        }

        let expected_host = format_tailscale_host(&magic_dns_host, serve_port);
        let base_url = format!("https://{expected_host}");
        let (stop_tx, stop_rx) = watch::channel(false);
        let ingress_mode = IngressMode::TailscaleServe {
            host: expected_host.clone(),
        };
        let task = tokio::spawn(serve_ingress_listener(
            listener,
            server_state,
            ingress_mode,
            MAX_CONCURRENT_CONNECTIONS,
            stop_rx,
        ));

        let serve_port_arg = format!("--https={serve_port}");
        let target_arg = format!("http://127.0.0.1:{ingress_port}");
        let cmd_res = run_tailscale_command(
            &bin,
            &["serve", "--bg", "--yes", &serve_port_arg, &target_arg],
            self.serve_timeout(),
        )
        .await;

        let failed_msg = match cmd_res {
            Ok(cmd) if cmd.timed_out => {
                let timeout_holder = check_serve_root_holder_raw(
                    &bin,
                    &magic_dns_host,
                    serve_port,
                    DEFAULT_SERVE_PATH,
                    Some(ingress_port),
                )
                .await;
                if timeout_holder == ServeRootHolder::Ours {
                    let _ = remove_serve_route_at_path(&bin, serve_port, DEFAULT_SERVE_PATH).await;
                }
                Some("Tailscale serve configuration timed out.".to_string())
            }
            Ok(cmd) if cmd.exit_code != Some(0) => {
                let detail = cmd.stderr.trim();
                Some(if detail.is_empty() {
                    "Tailscale serve configuration failed.".to_string()
                } else {
                    format!("Tailscale serve configuration failed: {detail}")
                })
            }
            Err(err) => Some(format!("Failed to invoke tailscale serve: {err}")),
            Ok(_) => None,
        };

        if let Some(msg) = failed_msg {
            let _ = stop_tx.send(true);
            task.abort();
            let post_fail_holder = check_serve_root_holder_raw(
                &bin,
                &magic_dns_host,
                serve_port,
                DEFAULT_SERVE_PATH,
                Some(ingress_port),
            )
            .await;
            if !matches!(
                post_fail_holder,
                ServeRootHolder::Ours | ServeRootHolder::Unreadable
            ) {
                self.remove_owner_file_if_matches(serve_port, ingress_port);
            }
            return Err(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_serve_failed",
                msg,
            ));
        }

        let verified_holder = check_serve_root_holder_raw(
            &bin,
            &magic_dns_host,
            serve_port,
            DEFAULT_SERVE_PATH,
            Some(ingress_port),
        )
        .await;
        if verified_holder != ServeRootHolder::Ours {
            let _ = stop_tx.send(true);
            task.abort();
            if verified_holder != ServeRootHolder::Unreadable {
                self.remove_owner_file_if_matches(serve_port, ingress_port);
            }
            return Err(match verified_holder {
                ServeRootHolder::Funnel => TailscaleServeError::funnel_enabled(serve_port),
                ServeRootHolder::Other => TailscaleServeError::route_in_use(serve_port),
                ServeRootHolder::Unreadable => TailscaleServeError::status_unreadable(serve_port),
                ServeRootHolder::None | ServeRootHolder::Dead | ServeRootHolder::Ours => {
                    TailscaleServeError::new(
                        StatusCode::BAD_GATEWAY,
                        "tailscale_serve_failed",
                        "Tailscale Serve status did not confirm the active route.",
                    )
                }
            });
        }

        let generation = ACTIVE_GENERATION_SEQ.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.runtime.lock() {
            guard.last_error = None;
            guard.last_error_serve_port = None;
            guard.active = Some(ActiveServeHandle {
                generation,
                magic_dns_host: magic_dns_host.clone(),
                expected_host: expected_host.clone(),
                base_url: base_url.clone(),
                serve_port,
                ingress_port,
                tailscale_ips: probe.tailscale_ips.clone(),
                stop_tx,
                task,
            });
        }

        let state = if paired_device_count > 0 {
            "paired_active"
        } else {
            "serve_ready"
        };
        Ok(TailscaleStatus {
            feature_enabled: true,
            enabled: true,
            available: true,
            ok: true,
            state,
            host: Some(expected_host),
            magic_dns_name: Some(magic_dns_host.clone()),
            dns_name: Some(magic_dns_host),
            base_url: Some(base_url),
            serve_port,
            ts_ingress_port: Some(ingress_port),
            tailscale_ips: probe.tailscale_ips,
            https_serve_enabled: true,
            paired_device_count,
            last_error: None,
        })
    }

    pub async fn disable(
        &self,
        paired_device_count: u32,
    ) -> Result<TailscaleStatus, TailscaleServeError> {
        let _guard = self.transition_lock.lock().await;
        let desired_port = self
            .snapshot_active()
            .map(|snap| snap.serve_port)
            .or_else(|| self.read_desired_state().map(|s| s.serve_port))
            .unwrap_or(DEFAULT_TAILSCALE_SERVE_PORT);
        let persist_err = self
            .write_desired_state(TailscaleServeDesiredState {
                desired: false,
                serve_port: desired_port,
            })
            .err();
        let teardown_err = self.teardown_active().await;
        if let Some(err) = teardown_err.or(persist_err) {
            if let Ok(mut guard) = self.runtime.lock() {
                guard.last_error = Some(TailscaleLastError {
                    code: err.code.to_string(),
                    message: err.message.clone(),
                });
                guard.last_error_serve_port = Some(desired_port);
            }
            return Err(err);
        }
        if let Ok(mut guard) = self.runtime.lock() {
            guard.last_error = None;
            guard.last_error_serve_port = None;
        }
        Ok(self.status(paired_device_count, false).await)
    }

    pub async fn restore_desired_serve(
        &self,
        server_state: Arc<ServerState>,
        paired_device_count: u32,
        mut shutdown_rx: watch::Receiver<bool>,
        retry_delays: &[Duration],
    ) -> bool {
        let mut retry_idx = 0usize;
        loop {
            if *shutdown_rx.borrow() {
                return false;
            }
            if !matches!(
                server_state.host_state.current_mode(),
                HostMode::Normal | HostMode::BootHold
            ) {
                return false;
            }
            let Some(current) = self.read_desired_state() else {
                return false;
            };
            if !current.desired {
                return false;
            }
            match self
                .enable(
                    Arc::clone(&server_state),
                    current.serve_port,
                    paired_device_count,
                )
                .await
            {
                Ok(_) => return true,
                Err(err) => {
                    eprintln!(
                        "af-desk-server: tailscale serve auto-restore failed ({}): {}",
                        err.code, err.message
                    );
                    if !is_transient_restore_error(err.code) || retry_idx >= retry_delays.len() {
                        return false;
                    }
                    let delay = retry_delays[retry_idx];
                    retry_idx += 1;
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        changed = shutdown_rx.changed() => {
                            if changed.is_err() || *shutdown_rx.borrow() {
                                return false;
                            }
                        }
                    }
                }
            }
        }
    }

    pub async fn shutdown(&self) {
        let _guard = self.transition_lock.lock().await;
        if let Some(snap) = self.snapshot_active() {
            let _ = self.ensure_desired_if_absent(snap.serve_port);
        }
        let _ = self.teardown_active().await;
    }

    async fn teardown_active(&self) -> Option<TailscaleServeError> {
        let taken = self
            .runtime
            .lock()
            .ok()
            .and_then(|mut guard| guard.active.take());

        let (host, serve_port, path, ingress_port) = if let Some(mut handle) = taken {
            let _ = handle.stop_tx.send(true);
            handle.task.abort();
            let owner = TailscaleServeOwner {
                host: normalize_magic_dns_host(&handle.magic_dns_host),
                serve_port: handle.serve_port,
                path: DEFAULT_SERVE_PATH.to_string(),
                ingress_port: handle.ingress_port,
                pid: std::process::id(),
            };
            let _ = self.write_owner_file(&owner);
            let _ = &mut handle;
            (owner.host, owner.serve_port, owner.path, owner.ingress_port)
        } else if let Some(owner) = self.read_owner_file() {
            (owner.host, owner.serve_port, owner.path, owner.ingress_port)
        } else {
            return None;
        };

        let Some(bin) = self.resolve_bin() else {
            return Some(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_disable_serve_failed",
                "Tailscale CLI is not installed on this machine.",
            ));
        };

        let holder =
            check_serve_root_holder_raw(&bin, &host, serve_port, &path, Some(ingress_port)).await;
        match holder {
            ServeRootHolder::None | ServeRootHolder::Other | ServeRootHolder::Dead => {
                self.remove_owner_file_if_matches(serve_port, ingress_port);
                return None;
            }
            ServeRootHolder::Funnel => {
                return Some(TailscaleServeError::funnel_enabled(serve_port));
            }
            ServeRootHolder::Unreadable => {
                return Some(TailscaleServeError::new(
                    StatusCode::BAD_GATEWAY,
                    "tailscale_disable_serve_failed",
                    "Failed to verify Tailscale Serve route ownership before teardown.",
                ));
            }
            ServeRootHolder::Ours => {}
        }

        if let Err(err) = remove_serve_route_at_path(&bin, serve_port, &path).await {
            return Some(err);
        }

        let after =
            check_serve_root_holder_raw(&bin, &host, serve_port, &path, Some(ingress_port)).await;
        if after == ServeRootHolder::Funnel {
            return Some(TailscaleServeError::funnel_enabled(serve_port));
        }
        if matches!(after, ServeRootHolder::Ours | ServeRootHolder::Unreadable) {
            return Some(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_disable_serve_failed",
                "Tailscale Serve route remained active or unreadable after teardown.",
            ));
        }

        self.remove_owner_file_if_matches(serve_port, ingress_port);
        None
    }
}

fn is_transient_restore_error(code: &str) -> bool {
    matches!(
        code,
        "tailscale_not_running"
            | "tailscale_timeout"
            | "tailscale_unavailable"
            | "tailscale_status_failed"
            | "tailscale_status_invalid"
            | "tailscale_serve_failed"
    )
}

pub(crate) fn write_json_atomic_durable<T: Serialize>(
    path: &Path,
    val: &T,
    private_mode: bool,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let encoded =
        serde_json::to_vec_pretty(val).map_err(|err| std::io::Error::other(err.to_string()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| std::io::Error::other("invalid target file name"))?;
    let pid = std::process::id();
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = path.with_file_name(format!("{file_name}.tmp-{pid}-{seq}"));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if private_mode { 0o600 } else { 0o644 });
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
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    #[cfg(unix)]
    {
        let sync_dir = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let dir_file = fs::File::open(sync_dir)?;
        dir_file.sync_all()?;
    }
    Ok(())
}

async fn remove_serve_route_at_path(
    bin: &Path,
    serve_port: u16,
    serve_path: &str,
) -> Result<(), TailscaleServeError> {
    let serve_port_arg = format!("--https={serve_port}");
    let set_path_arg = format!("--set-path={}", normalize_serve_path(serve_path));
    let cmd_res = run_tailscale_command(
        bin,
        &["serve", &serve_port_arg, &set_path_arg, "off"],
        TAILSCALE_SERVE_TIMEOUT,
    )
    .await;
    match cmd_res {
        Ok(cmd) if !cmd.timed_out && cmd.exit_code == Some(0) => Ok(()),
        Ok(cmd) if classify_stderr(&cmd.stderr) == StderrDiag::NoExistingHandler => Ok(()),
        Ok(cmd) if cmd.timed_out => Err(TailscaleServeError::new(
            StatusCode::BAD_GATEWAY,
            "tailscale_disable_serve_failed",
            "Timed out while turning off Tailscale Serve.",
        )),
        Ok(cmd) => Err(TailscaleServeError::new(
            StatusCode::BAD_GATEWAY,
            "tailscale_disable_serve_failed",
            format!(
                "Failed to remove Tailscale Serve route: {}",
                cmd.stderr.trim()
            ),
        )),
        Err(err) => Err(TailscaleServeError::new(
            StatusCode::BAD_GATEWAY,
            "tailscale_disable_serve_failed",
            format!("Failed to invoke tailscale serve off: {err}"),
        )),
    }
}

fn normalize_magic_dns_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn normalize_serve_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        DEFAULT_SERVE_PATH.to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

pub fn discover_tailscale_bin() -> Option<PathBuf> {
    if let Some(override_bin) = std::env::var_os(TAILSCALE_BIN_ENV)
        && !override_bin.is_empty()
    {
        let path = PathBuf::from(override_bin);
        return is_executable_file(&path).then_some(path);
    }

    #[cfg(target_os = "macos")]
    {
        let macos_app_cli = Path::new("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        if is_executable_file(macos_app_cli) {
            return Some(macos_app_cli.to_path_buf());
        }
    }

    let bin_name = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }

    for fixed in [
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    ] {
        let candidate = Path::new(fixed);
        if is_executable_file(candidate) {
            return Some(candidate.to_path_buf());
        }
    }

    None
}

fn is_error_resolved_by_probe(code: &str, probe: &TailscaleProbeResult) -> bool {
    match code {
        "tailscale_not_running"
        | "tailscale_not_installed"
        | "tailscale_needs_login"
        | "tailscale_timeout"
        | "tailscale_status_failed"
        | "tailscale_status_invalid"
        | "tailscale_unavailable" => probe.running,
        "tailscale_magicdns_missing" => probe.running && probe.dns_name.is_some(),
        "tailscale_https_disabled" => probe.running && probe.https_serve_enabled,
        _ => false,
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

struct CliOutput {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

async fn read_capped_pipe<R: tokio::io::AsyncRead + Unpin>(mut pipe: R) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let remaining = MAX_CLI_OUTPUT_BYTES.saturating_sub(buf.len());
                if remaining == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n.min(remaining)]);
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn run_tailscale_command(
    bin: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<CliOutput, std::io::Error> {
    let mut command = Command::new(bin);
    crate::publish_credential::strip_publish_credential_env(&mut command);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if std::env::var_os("TERM").filter(|v| !v.is_empty()).is_none() {
        command.env("TERM", "dumb");
    }
    let mut child = command.spawn()?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let wait_future = async {
        let out_fut = async {
            match stdout_pipe {
                Some(p) => read_capped_pipe(p).await,
                None => String::new(),
            }
        };
        let err_fut = async {
            match stderr_pipe {
                Some(p) => read_capped_pipe(p).await,
                None => String::new(),
            }
        };
        let (status_res, stdout, stderr) = tokio::join!(child.wait(), out_fut, err_fut);
        (status_res, stdout, stderr)
    };

    match tokio::time::timeout(timeout, wait_future).await {
        Ok((status_res, stdout, stderr)) => {
            let exit_code = status_res?.code();
            Ok(CliOutput {
                exit_code,
                stdout,
                stderr,
                timed_out: false,
            })
        }
        Err(_) => {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
            Ok(CliOutput {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: true,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StderrDiag {
    NoExistingHandler,
    NotLoggedIn,
    NotRunning,
    Unknown,
}

fn classify_stderr(stderr: &str) -> StderrDiag {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("no handler")
        || lower.contains("not found")
        || lower.contains("does not exist")
        || lower.contains("no serve config")
    {
        return StderrDiag::NoExistingHandler;
    }
    if lower.contains("not logged in")
        || lower.contains("needs login")
        || lower.contains("logged out")
        || lower.contains("login required")
    {
        return StderrDiag::NotLoggedIn;
    }
    if lower.contains("failed to connect to local tailscaled")
        || lower.contains("tailscaled")
        || lower.contains("not running")
        || lower.contains("stopped")
    {
        return StderrDiag::NotRunning;
    }
    StderrDiag::Unknown
}

fn unconfigured_probe(
    available: bool,
    backend_state: &str,
    code: &str,
    message: impl Into<String>,
) -> TailscaleProbeResult {
    let msg = message.into();
    TailscaleProbeResult {
        available,
        installed: available,
        running: false,
        connected: false,
        backend_state: backend_state.to_string(),
        dns_name: None,
        magic_dns_name: None,
        host: None,
        tailscale_ips: Vec::new(),
        tailscale_ipv4: None,
        tailnet_name: None,
        https_serve_enabled: false,
        peer_count: 0,
        online_peer_count: 0,
        error_code: Some(code.to_string()),
        error_message: Some(msg.clone()),
        error: Some(msg),
    }
}

fn is_tailscale_cgnat_ipv4(ip: &str) -> bool {
    let Ok(std::net::IpAddr::V4(v4)) = ip.parse::<std::net::IpAddr>() else {
        return false;
    };
    let octets = v4.octets();
    octets[0] == 100 && (64..=127).contains(&octets[1])
}

fn is_tailscale_ip(ip: &str) -> bool {
    let Ok(addr) = ip.parse::<std::net::IpAddr>() else {
        return false;
    };
    match addr {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 100 && (64..=127).contains(&octets[1])
        }
        std::net::IpAddr::V6(v6) => {
            let segs = v6.segments();
            segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
        }
    }
}

fn has_non_empty_cert_domains(val: Option<&Value>) -> bool {
    val.and_then(Value::as_array).is_some_and(|arr| {
        arr.iter()
            .filter_map(Value::as_str)
            .any(|s| !s.trim().is_empty())
    })
}

fn infer_tailnet_name(root: &Value, dns_name: Option<&str>) -> Option<String> {
    if let Some(current) = root.get("CurrentTailnet").and_then(Value::as_object) {
        if let Some(name) = current
            .get("Name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(name.to_string());
        }
        if let Some(suffix) = current
            .get("MagicDNSSuffix")
            .and_then(Value::as_str)
            .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            return Some(suffix);
        }
    }
    if let Some(suffix) = root
        .get("MagicDNSSuffix")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        return Some(suffix);
    }
    dns_name
        .and_then(|d| d.split_once('.'))
        .map(|(_, rest)| rest.to_string())
        .filter(|s| !s.is_empty())
}

fn summarize_cli_diagnostic(raw: &str) -> Option<String> {
    const MAX_DIAG_CHARS: usize = 240;
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    let mut chars = normalized.chars();
    let excerpt: String = chars.by_ref().take(MAX_DIAG_CHARS).collect();
    if chars.next().is_some() {
        Some(format!("{excerpt}..."))
    } else {
        Some(excerpt)
    }
}

fn format_cli_diagnostic(primary: &str, secondary: &str) -> Option<String> {
    match (
        summarize_cli_diagnostic(primary),
        summarize_cli_diagnostic(secondary),
    ) {
        (Some(p), Some(s)) if p != s && !p.contains(&s) => Some(format!("{p} ({s})")),
        (Some(p), _) => Some(p),
        (None, Some(s)) => Some(s),
        (None, None) => None,
    }
}

pub fn parse_status_json(json_text: &str) -> TailscaleProbeResult {
    let Ok(root) = serde_json::from_str::<Value>(json_text) else {
        let msg = match summarize_cli_diagnostic(json_text) {
            Some(detail) => format!("Tailscale status returned unreadable JSON: {detail}"),
            None => "Tailscale status returned unreadable JSON.".to_string(),
        };
        return unconfigured_probe(true, "Unavailable", "tailscale_status_invalid", msg);
    };
    let Some(root_obj) = root.as_object() else {
        let msg = match summarize_cli_diagnostic(json_text) {
            Some(detail) => format!("Tailscale status payload is malformed: {detail}"),
            None => "Tailscale status payload is malformed.".to_string(),
        };
        return unconfigured_probe(true, "Unavailable", "tailscale_status_invalid", msg);
    };

    let backend_state = root_obj
        .get("BackendState")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown")
        .to_string();
    let running = backend_state == "Running";

    let self_obj = root_obj.get("Self").and_then(Value::as_object);
    let dns_name = self_obj
        .and_then(|s| s.get("DNSName"))
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut tailscale_ips = Vec::new();
    if let Some(raw_ips) = self_obj
        .and_then(|s| s.get("TailscaleIPs"))
        .and_then(Value::as_array)
    {
        for item in raw_ips {
            if let Some(ip) = item.as_str().map(str::trim).filter(|s| is_tailscale_ip(s)) {
                tailscale_ips.push(ip.to_string());
            }
        }
    }
    let tailscale_ipv4 = tailscale_ips
        .iter()
        .find(|ip| is_tailscale_cgnat_ipv4(ip))
        .cloned();

    let cap_https = self_obj
        .and_then(|s| s.get("CapMap"))
        .and_then(Value::as_object)
        .is_some_and(|cap| cap.contains_key("https"));
    let cert_domains = has_non_empty_cert_domains(root_obj.get("CertDomains"))
        || has_non_empty_cert_domains(self_obj.and_then(|s| s.get("CertDomains")));
    let https_serve_enabled = cap_https || cert_domains;

    let mut peer_count = 0u32;
    let mut online_peer_count = 0u32;
    if let Some(peers) = root_obj.get("Peer").and_then(Value::as_object) {
        for peer in peers.values() {
            if let Some(p) = peer.as_object() {
                peer_count = peer_count.saturating_add(1);
                if p.get("Online").and_then(Value::as_bool) == Some(true) {
                    online_peer_count = online_peer_count.saturating_add(1);
                }
            }
        }
    }

    let tailnet_name = infer_tailnet_name(&root, dns_name.as_deref());
    let connected = running && (dns_name.is_some() || tailscale_ipv4.is_some());

    let (error_code, error_message) = if !running {
        let code = if backend_state == "NeedsLogin" {
            "tailscale_needs_login"
        } else {
            "tailscale_not_running"
        };
        (
            Some(code.to_string()),
            Some(format!("Tailscale backend state is {backend_state}.")),
        )
    } else if dns_name.is_none() {
        (
            Some("tailscale_magicdns_missing".to_string()),
            Some(
                "Tailscale MagicDNS name is unavailable. Enable MagicDNS in Tailscale Admin → DNS."
                    .to_string(),
            ),
        )
    } else {
        (None, None)
    };

    TailscaleProbeResult {
        available: true,
        installed: true,
        running,
        connected,
        backend_state,
        dns_name: dns_name.clone(),
        magic_dns_name: dns_name.clone(),
        host: dns_name,
        tailscale_ips,
        tailscale_ipv4,
        tailnet_name,
        https_serve_enabled,
        peer_count,
        online_peer_count,
        error_code,
        error_message: error_message.clone(),
        error: error_message,
    }
}

pub fn format_tailscale_host(magic_dns_name: &str, serve_port: u16) -> String {
    let host = magic_dns_name
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if serve_port == DEFAULT_TAILSCALE_SERVE_PORT {
        host
    } else {
        format!("{host}:{serve_port}")
    }
}

fn parse_tailscale_host_and_port(raw: &str) -> (String, u16) {
    if let Some((host, port_str)) = raw.rsplit_once(':')
        && let Ok(port) = port_str.trim().parse::<u16>()
        && port > 0
    {
        return (normalize_magic_dns_host(host), port);
    }
    (normalize_magic_dns_host(raw), DEFAULT_TAILSCALE_SERVE_PORT)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServeRootHolder {
    None,
    Ours,
    Dead,
    Other,
    Funnel,
    Unreadable,
}

async fn check_serve_root_holder_raw(
    bin: &Path,
    magic_dns_host: &str,
    serve_port: u16,
    serve_path: &str,
    our_ingress_port: Option<u16>,
) -> ServeRootHolder {
    let Ok(cmd) = run_tailscale_command(
        bin,
        &["serve", "status", "--json"],
        TAILSCALE_COMMAND_TIMEOUT,
    )
    .await
    else {
        return ServeRootHolder::Unreadable;
    };
    if cmd.timed_out || cmd.exit_code != Some(0) {
        if classify_stderr(&cmd.stderr) == StderrDiag::NoExistingHandler {
            return ServeRootHolder::None;
        }
        return ServeRootHolder::Unreadable;
    }
    parse_serve_path_holder(
        &cmd.stdout,
        magic_dns_host,
        serve_port,
        serve_path,
        our_ingress_port,
    )
    .await
}

async fn parse_serve_path_holder(
    json_text: &str,
    magic_dns_host: &str,
    serve_port: u16,
    serve_path: &str,
    our_ingress_port: Option<u16>,
) -> ServeRootHolder {
    let trimmed = json_text.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return ServeRootHolder::None;
    }
    let Ok(root) = serde_json::from_str::<Value>(trimmed) else {
        return ServeRootHolder::Unreadable;
    };
    let Some(rec) = root.as_object() else {
        return ServeRootHolder::Unreadable;
    };

    let mut blocks = Vec::new();
    if collect_serve_blocks(rec, &mut blocks).is_err() {
        return ServeRootHolder::Unreadable;
    }

    let normalized_path = normalize_serve_path(serve_path);
    let mut combined = ServeRootHolder::None;
    for block in blocks {
        let holder = inspect_serve_block(
            block,
            magic_dns_host,
            serve_port,
            &normalized_path,
            our_ingress_port,
        )
        .await;
        combined = merge_serve_holders(combined, holder);
        if combined == ServeRootHolder::Funnel {
            return ServeRootHolder::Funnel;
        }
    }
    combined
}

fn collect_serve_blocks<'a>(
    root: &'a serde_json::Map<String, Value>,
    out: &mut Vec<&'a serde_json::Map<String, Value>>,
) -> Result<(), ()> {
    let mut stack = vec![(root, 0usize)];
    while let Some((block, depth)) = stack.pop() {
        out.push(block);
        if let Some(fg_val) = block.get("Foreground")
            && !fg_val.is_null()
        {
            if depth >= MAX_FOREGROUND_DEPTH {
                return Err(());
            }
            let fg_map = fg_val.as_object().ok_or(())?;
            for child in fg_map.values() {
                if child.is_null() {
                    continue;
                }
                let child_obj = child.as_object().ok_or(())?;
                stack.push((child_obj, depth + 1));
            }
        }
    }
    Ok(())
}

fn merge_serve_holders(a: ServeRootHolder, b: ServeRootHolder) -> ServeRootHolder {
    let rank = |h: ServeRootHolder| match h {
        ServeRootHolder::None => 0u8,
        ServeRootHolder::Dead => 1,
        ServeRootHolder::Ours => 2,
        ServeRootHolder::Unreadable => 3,
        ServeRootHolder::Other => 4,
        ServeRootHolder::Funnel => 5,
    };
    if rank(b) > rank(a) { b } else { a }
}

fn normalize_web_key(key: &str) -> String {
    if let Some((host, port)) = key.rsplit_once(':') {
        format!("{}:{}", normalize_magic_dns_host(host), port.trim())
    } else {
        key.trim().to_ascii_lowercase()
    }
}

fn is_funnel_key_match(key: &str, magic_dns_host: &str, serve_port: u16) -> bool {
    let trimmed = key.trim();
    let norm_host = normalize_magic_dns_host(magic_dns_host);
    let expected_key = format!("{norm_host}:{serve_port}");
    let port_str = serve_port.to_string();
    normalize_web_key(trimmed) == expected_key
        || trimmed == port_str
        || trimmed == format!(":{serve_port}")
        || trimmed == format!("*:{serve_port}")
        || (serve_port == DEFAULT_TAILSCALE_SERVE_PORT
            && !norm_host.is_empty()
            && normalize_magic_dns_host(trimmed) == norm_host)
}

async fn inspect_serve_block(
    rec: &serde_json::Map<String, Value>,
    magic_dns_host: &str,
    serve_port: u16,
    serve_path: &str,
    our_ingress_port: Option<u16>,
) -> ServeRootHolder {
    if let Some(allow_funnel_val) = rec.get("AllowFunnel")
        && !allow_funnel_val.is_null()
    {
        let Some(allow_funnel_map) = allow_funnel_val.as_object() else {
            return ServeRootHolder::Unreadable;
        };
        for (key, enabled_val) in allow_funnel_map {
            if is_funnel_key_match(key, magic_dns_host, serve_port) {
                if enabled_val.as_bool() == Some(true) {
                    return ServeRootHolder::Funnel;
                }
                if !enabled_val.is_null() && !enabled_val.is_boolean() {
                    return ServeRootHolder::Unreadable;
                }
            }
        }
    }

    let tcp_val = rec.get("TCP");
    let tcp = match tcp_val {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_object() {
            Some(obj) => Some(obj),
            None => return ServeRootHolder::Unreadable,
        },
    };
    let web_val = rec.get("Web");
    let web = match web_val {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_object() {
            Some(obj) => Some(obj),
            None => return ServeRootHolder::Unreadable,
        },
    };
    if web.is_none() && tcp.is_none() {
        return ServeRootHolder::None;
    }

    let port_key = serve_port.to_string();
    if let Some(tcp_map) = tcp
        && let Some(tcp_raw) = tcp_map.get(&port_key)
        && !tcp_raw.is_null()
    {
        let Some(tcp_entry) = tcp_raw.as_object() else {
            return ServeRootHolder::Unreadable;
        };
        if tcp_entry.contains_key("TCPForward") || tcp_entry.contains_key("TerminateTLS") {
            return ServeRootHolder::Other;
        }
    }

    let Some(web_map) = web else {
        return ServeRootHolder::None;
    };
    let expected_key = format!("{}:{serve_port}", normalize_magic_dns_host(magic_dns_host));
    let Some((_, entry)) = web_map
        .iter()
        .find(|(k, _)| normalize_web_key(k) == expected_key)
    else {
        return ServeRootHolder::None;
    };
    let Some(handlers) = entry.get("Handlers").and_then(Value::as_object) else {
        return ServeRootHolder::Unreadable;
    };
    let Some(root_handler) = handlers.get(serve_path) else {
        return ServeRootHolder::None;
    };
    let Some(root_obj) = root_handler.as_object() else {
        return ServeRootHolder::Unreadable;
    };
    let Some(proxy) = root_obj
        .get("Proxy")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return ServeRootHolder::Other;
    };
    let Some(target) = parse_loopback_proxy_target(proxy) else {
        return ServeRootHolder::Other;
    };
    if our_ingress_port == Some(target.port) && target.family == LoopbackFamily::Ipv4 {
        return ServeRootHolder::Ours;
    }
    if is_loopback_port_alive(target).await {
        ServeRootHolder::Other
    } else {
        ServeRootHolder::Dead
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopbackFamily {
    Ipv4,
    Ipv6,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoopbackProxyTarget {
    family: LoopbackFamily,
    port: u16,
}

fn parse_loopback_proxy_target(proxy_target: &str) -> Option<LoopbackProxyTarget> {
    let parsed = Url::parse(proxy_target).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?;
    let family = match host {
        "127.0.0.1" => LoopbackFamily::Ipv4,
        "[::1]" => LoopbackFamily::Ipv6,
        "localhost" => LoopbackFamily::Both,
        _ => return None,
    };
    let port = parsed.port_or_known_default()?;
    Some(LoopbackProxyTarget { family, port })
}

async fn probe_tcp_addr(addr: SocketAddr) -> bool {
    matches!(
        tokio::time::timeout(TAILSCALE_PORT_PROBE_TIMEOUT, TcpStream::connect(addr)).await,
        Ok(Ok(_))
    )
}

async fn is_loopback_port_alive(target: LoopbackProxyTarget) -> bool {
    match target.family {
        LoopbackFamily::Ipv4 => {
            probe_tcp_addr(SocketAddr::from(([127, 0, 0, 1], target.port))).await
        }
        LoopbackFamily::Ipv6 => {
            probe_tcp_addr(SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], target.port))).await
        }
        LoopbackFamily::Both => {
            let mut v4 = std::pin::pin!(probe_tcp_addr(SocketAddr::from((
                [127, 0, 0, 1],
                target.port
            ))));
            let mut v6 = std::pin::pin!(probe_tcp_addr(SocketAddr::from((
                [0, 0, 0, 0, 0, 0, 0, 1],
                target.port
            ))));
            tokio::select! {
                ok4 = &mut v4 => {
                    if ok4 {
                        true
                    } else {
                        v6.await
                    }
                }
                ok6 = &mut v6 => {
                    if ok6 {
                        true
                    } else {
                        v4.await
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, HostMode};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-desk-ts-unit-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create unit temp dir");
        dir
    }

    fn write_test_script(path: &Path, script: &str) {
        fs::write(path, script).expect("write test script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).expect("stat script").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).expect("chmod script");
        }
    }

    fn reserve_loopback_sockets() -> (tokio::net::TcpSocket, tokio::net::TcpSocket, u16) {
        for _ in 0..16 {
            let v4 = tokio::net::TcpSocket::new_v4().expect("create IPv4 socket");
            v4.bind(SocketAddr::from(([127, 0, 0, 1], 0)))
                .expect("reserve IPv4 port");
            let port = v4.local_addr().expect("v4 local addr").port();
            let v6 = tokio::net::TcpSocket::new_v6().expect("create IPv6 socket");
            match v6.bind(SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port))) {
                Ok(()) => return (v4, v6, port),
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
                Err(error) => panic!("reserve IPv6 port: {error}"),
            }
        }
        panic!("could not reserve the same loopback port on IPv4 and IPv6");
    }

    #[tokio::test]
    async fn parse_serve_path_holder_detects_top_level_and_foreground_allow_funnel() {
        let (v4, _v6, ingress_port) = reserve_loopback_sockets();
        let _v4_listener = v4.listen(16).expect("listen on IPv4 loopback");
        let host = "desk-mac.tailnet.ts.net";

        let top_host_port = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"AllowFunnel":{{"desk-mac.tailnet.ts.net:443":true}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&top_host_port, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Funnel
        );

        let top_port_only = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"AllowFunnel":{{"443":true}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&top_port_only, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Funnel
        );

        let top_colon_port = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"AllowFunnel":{{":443":true}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&top_colon_port, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Funnel
        );

        let fg_same_block = format!(
            r#"{{"Foreground":{{"sess-1":{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"AllowFunnel":{{"desk-mac.tailnet.ts.net:443":true}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&fg_same_block, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Funnel
        );

        let fg_split_block = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"Foreground":{{"sess-2":{{"AllowFunnel":{{"443":true}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&fg_split_block, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Funnel
        );

        let disabled_funnel = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"AllowFunnel":{{"desk-mac.tailnet.ts.net:443":false,"desk-mac.tailnet.ts.net:8443":true}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&disabled_funnel, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Ours
        );

        let malformed_funnel = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{ingress_port}"}}}}}}}},"AllowFunnel":{{"desk-mac.tailnet.ts.net:443":"yes"}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&malformed_funnel, host, 443, "/", Some(ingress_port)).await,
            ServeRootHolder::Unreadable
        );
    }

    #[tokio::test]
    async fn parse_serve_path_holder_ipv6_and_localhost_deterministic() {
        let host = "desk-mac.tailnet.ts.net";
        let v6_listener = TcpListener::bind(("::1", 0))
            .await
            .expect("bind IPv6 loopback listener");
        let v6_port = v6_listener.local_addr().expect("v6 local addr").port();

        let v6_json = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://[::1]:{v6_port}"}}}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&v6_json, host, 443, "/", Some(v6_port)).await,
            ServeRootHolder::Other
        );
        assert_eq!(
            parse_serve_path_holder(&v6_json, host, 443, "/", None).await,
            ServeRootHolder::Other
        );

        let localhost_v6_json = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://localhost:{v6_port}"}}}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&localhost_v6_json, host, 443, "/", Some(v6_port)).await,
            ServeRootHolder::Other
        );
        assert_eq!(
            parse_serve_path_holder(&localhost_v6_json, host, 443, "/", None).await,
            ServeRootHolder::Other
        );
        drop(v6_listener);

        let (v4, _v6, v4_port) = reserve_loopback_sockets();
        let localhost_v4_json = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://localhost:{v4_port}"}}}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&localhost_v4_json, host, 443, "/", Some(v4_port)).await,
            ServeRootHolder::Dead
        );
        assert_eq!(
            parse_serve_path_holder(&localhost_v4_json, host, 443, "/", None).await,
            ServeRootHolder::Dead
        );
        let _v4_listener = v4.listen(16).expect("listen on IPv4 loopback");
        let dead_v6_json = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://[::1]:{v4_port}"}}}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&dead_v6_json, host, 443, "/", Some(v4_port)).await,
            ServeRootHolder::Dead
        );

        let v4_ours_json = format!(
            r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{v4_port}"}}}}}}}}}}"#
        );
        assert_eq!(
            parse_serve_path_holder(&v4_ours_json, host, 443, "/", Some(v4_port)).await,
            ServeRootHolder::Ours
        );
        assert_eq!(
            parse_serve_path_holder(&v4_ours_json, host, 443, "/", None).await,
            ServeRootHolder::Other
        );

        assert_eq!(
            parse_serve_path_holder(&localhost_v4_json, host, 443, "/", Some(v4_port)).await,
            ServeRootHolder::Other
        );
        assert_eq!(
            parse_serve_path_holder(&localhost_v4_json, host, 443, "/", None).await,
            ServeRootHolder::Other
        );
    }

    #[tokio::test]
    async fn enable_timeout_rechecks_holder_before_calling_off() {
        let root = test_temp_dir("enable-timeout-check");
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            version: "0.7.10-ts-unit".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "inst-ts-unit".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(config, 0, None)
                .await
                .expect("server state"),
        );

        let foreign_listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind foreign listener");
        let foreign_port = foreign_listener.local_addr().expect("foreign addr").port();

        let args_log_other = root.join("args-other.log");
        let state_other = root.join("serve-other.txt");
        let stub_other = bin_dir.join("tailscale-timeout-other");
        let script_other = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"{log}\"\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
               if [ -s \"{state}\" ]; then\n\
                 IFS='|' read -r sp tgt < \"{state}\"\n\
                 printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
               else\n\
                 printf '{{}}\\n'\n\
               fi\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
               printf '443|http://127.0.0.1:{foreign_port}\\n' > \"{state}\"\n\
               sleep 1\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
             exit 1\n",
            log = args_log_other.display(),
            state = state_other.display(),
            foreign_port = foreign_port,
        );
        write_test_script(&stub_other, &script_other);

        let manager = TailscaleServeManager::with_data_dir(Some(data_dir.clone()));
        manager.set_test_serve_timeout(Some(Duration::from_millis(150)));
        manager.set_test_binary(Some(stub_other));

        let err_other = manager
            .enable(Arc::clone(&state), 443, 0)
            .await
            .expect_err("timeout with foreign holder must fail");
        assert_eq!(err_other.code, "tailscale_serve_failed");
        let log_other = fs::read_to_string(&args_log_other).expect("read other log");
        assert!(
            !log_other.contains(" off"),
            "timeout must not invoke off when foreign route owns /: {log_other}"
        );
        assert!(state_other.is_file());

        let args_log_ours = root.join("args-ours.log");
        let state_ours = root.join("serve-ours.txt");
        let stub_ours = bin_dir.join("tailscale-timeout-ours");
        let script_ours = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"{log}\"\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
               if [ -s \"{state}\" ]; then\n\
                 IFS='|' read -r sp tgt < \"{state}\"\n\
                 printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
               else\n\
                 printf '{{}}\\n'\n\
               fi\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
               sp=\"${{4#--https=}}\"\n\
               printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
               sleep 1\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
             exit 1\n",
            log = args_log_ours.display(),
            state = state_ours.display(),
        );
        write_test_script(&stub_ours, &script_ours);

        manager.set_test_binary(Some(stub_ours));
        let err_ours = manager
            .enable(Arc::clone(&state), 443, 0)
            .await
            .expect_err("timeout with our holder must fail");
        assert_eq!(err_ours.code, "tailscale_serve_failed");
        let log_ours = fs::read_to_string(&args_log_ours).expect("read ours log");
        assert!(
            log_ours.contains("serve --https=443 --set-path=/ off"),
            "timeout must clean up our own /: {log_ours}"
        );
        assert!(!state_ours.exists());

        drop(foreign_listener);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_json_atomic_durable_persists_and_cleans_temp_files() {
        let root = test_temp_dir("atomic-durable");
        let target = root.join("owner.json");
        let payload = TailscaleServeOwner {
            host: "desk-mac.tailnet.ts.net".to_string(),
            serve_port: 443,
            path: "/".to_string(),
            ingress_port: 45678,
            pid: 42,
        };
        write_json_atomic_durable(&target, &payload, true).expect("write durable json");
        let read_back: TailscaleServeOwner =
            serde_json::from_str(&fs::read_to_string(&target).expect("read owner"))
                .expect("parse owner");
        assert_eq!(read_back, payload);

        let leftovers: Vec<_> = fs::read_dir(&root)
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn enable_timeout_with_localhost_target_does_not_call_off() {
        let root = test_temp_dir("enable-timeout-localhost");
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            version: "0.7.10-ts-unit".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "inst-ts-unit".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(config, 0, None)
                .await
                .expect("server state"),
        );

        let args_log = root.join("args.log");
        let state_file = root.join("serve.txt");
        let stub = bin_dir.join("tailscale-timeout-localhost");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"{log}\"\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
               if [ -s \"{state}\" ]; then\n\
                 IFS='|' read -r sp tgt < \"{state}\"\n\
                 printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
               else\n\
                 printf '{{}}\\n'\n\
               fi\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
               sp=\"${{4#--https=}}\"\n\
               port=\"${{5##*:}}\"\n\
               printf '%s|http://localhost:%s\\n' \"$sp\" \"$port\" > \"{state}\"\n\
               sleep 1\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
             exit 1\n",
            log = args_log.display(),
            state = state_file.display(),
        );
        write_test_script(&stub, &script);

        let manager = TailscaleServeManager::with_data_dir(Some(data_dir));
        manager.set_test_serve_timeout(Some(Duration::from_millis(150)));
        manager.set_test_binary(Some(stub));

        let err = manager
            .enable(Arc::clone(&state), 443, 0)
            .await
            .expect_err("timeout with localhost holder must fail");
        assert_eq!(err.code, "tailscale_serve_failed");
        let log = fs::read_to_string(&args_log).expect("read log");
        assert!(
            !log.contains(" off"),
            "timeout must not invoke off when localhost route owns /: {log}"
        );
        assert!(state_file.is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn reconcile_stale_owner_preserves_owner_and_aborts_enable_when_funnel_enabled() {
        let root = test_temp_dir("stale-owner-funnel");
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            version: "0.7.10-ts-unit".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "inst-ts-unit".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(config, 0, None)
                .await
                .expect("server state"),
        );

        let args_log = root.join("args.log");
        let stub = bin_dir.join("tailscale-stale-funnel");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"{log}\"\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:8443\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"http://127.0.0.1:45678\"}}}}}}}},\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:8443\":true}}}}\\n'\n\
               exit 0\n\
             fi\n\
             exit 1\n",
            log = args_log.display(),
        );
        write_test_script(&stub, &script);

        let stale_owner = TailscaleServeOwner {
            host: "desk-mac.tailnet.ts.net".to_string(),
            serve_port: 8443,
            path: "/".to_string(),
            ingress_port: 45678,
            pid: 999_999,
        };
        let owner_path = data_dir.join(TAILSCALE_OWNER_FILE);
        write_json_atomic_durable(&owner_path, &stale_owner, true).expect("write stale owner");
        let owner_before = fs::read_to_string(&owner_path).expect("read owner before");

        let manager = TailscaleServeManager::with_data_dir(Some(data_dir.clone()));
        manager.set_test_binary(Some(stub.clone()));

        let reconcile_err = manager
            .reconcile_stale_owner(&stub, &stale_owner, false)
            .await
            .expect_err("reconcile_stale_owner must fail when Funnel is enabled");
        assert_eq!(reconcile_err.status, StatusCode::CONFLICT);
        assert_eq!(reconcile_err.code, "tailscale_funnel_enabled");
        assert!(owner_path.is_file());
        assert_eq!(
            fs::read_to_string(&owner_path).expect("read owner after reconcile"),
            owner_before
        );

        let enable_err = manager
            .enable(Arc::clone(&state), 443, 0)
            .await
            .expect_err("enable must abort when stale owned route has Funnel enabled");
        assert_eq!(enable_err.status, StatusCode::CONFLICT);
        assert_eq!(enable_err.code, "tailscale_funnel_enabled");
        assert!(owner_path.is_file());
        assert_eq!(
            fs::read_to_string(&owner_path).expect("read owner after enable"),
            owner_before
        );

        let log = fs::read_to_string(&args_log).expect("read log");
        assert!(
            !log.contains("serve --bg"),
            "enable must abort before configuring a new serve route: {log}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn verify_pair_exchange_safe_checks_requested_port_and_preserves_active_other_port() {
        let root = test_temp_dir("verify-port-mismatch");
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            version: "0.7.10-ts-unit".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "inst-ts-unit".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(config, 0, None)
                .await
                .expect("server state"),
        );

        let state_file = root.join("serve-state.txt");
        let funnel_443_flag = root.join("funnel-443");
        let stub = bin_dir.join("tailscale-mismatch-port");
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
               funnel=\"\"\n\
               if [ -f \"{funnel}\" ]; then\n\
                 funnel=',\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:443\":true}}'\n\
               fi\n\
               if [ -s \"{state}\" ]; then\n\
                 IFS='|' read -r sp tgt < \"{state}\"\n\
                 printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}%s}}\\n' \"$sp\" \"$tgt\" \"$funnel\"\n\
               else\n\
                 printf '{{%s}}\\n' \"${{funnel#,}}\"\n\
               fi\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
               sp=\"${{4#--https=}}\"\n\
               printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
             exit 1\n",
            state = state_file.display(),
            funnel = funnel_443_flag.display(),
        );
        write_test_script(&stub, &script);

        let manager = TailscaleServeManager::with_data_dir(Some(data_dir.clone()));
        manager.set_test_binary(Some(stub));

        let status = manager
            .enable(Arc::clone(&state), 8443, 0)
            .await
            .expect("enable 8443");
        assert_eq!(status.serve_port, 8443);
        let owner_path = data_dir.join(TAILSCALE_OWNER_FILE);
        let owner_before = fs::read_to_string(&owner_path).expect("read owner");

        fs::write(&funnel_443_flag, "1").expect("set funnel 443");
        let funnel_err = manager
            .verify_pair_exchange_safe(Some("desk-mac.tailnet.ts.net"))
            .await
            .expect_err("port 443 funnel must fail closed");
        assert_eq!(funnel_err.code, "tailscale_funnel_enabled");
        assert!(manager.is_enabled());
        assert_eq!(
            manager
                .verified_active_snapshot()
                .await
                .map(|s| s.serve_port),
            Some(8443)
        );
        assert_eq!(
            fs::read_to_string(&owner_path).expect("owner after funnel mismatch"),
            owner_before
        );

        fs::remove_file(&funnel_443_flag).expect("clear funnel 443");
        let inactive_err = manager
            .verify_pair_exchange_safe(Some("desk-mac.tailnet.ts.net"))
            .await
            .expect_err("inactive port 443 target must fail closed");
        assert_eq!(inactive_err.code, "tailscale_unavailable");
        assert!(manager.is_enabled());
        assert_eq!(
            manager
                .verified_active_snapshot()
                .await
                .map(|s| s.serve_port),
            Some(8443)
        );

        manager
            .verify_pair_exchange_safe(Some("desk-mac.tailnet.ts.net:8443"))
            .await
            .expect("matching 8443 target must succeed");

        manager.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn teardown_active_preserves_owner_file_and_returns_funnel_on_disable_and_shutdown() {
        let root = test_temp_dir("teardown-funnel-owner");
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            version: "0.7.10-ts-unit".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "inst-ts-unit".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(config, 0, None)
                .await
                .expect("server state"),
        );

        let state_file = root.join("serve-state.txt");
        let funnel_flag = root.join("funnel-active");
        let args_log = root.join("args.log");
        let stub = bin_dir.join("tailscale-teardown-funnel");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"{log}\"\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
               if [ -s \"{state}\" ]; then\n\
                 IFS='|' read -r sp tgt < \"{state}\"\n\
                 if [ -f \"{funnel}\" ]; then\n\
                   printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}},\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:%s\":true}}}}\\n' \"$sp\" \"$tgt\" \"$sp\"\n\
                 else\n\
                   printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
                 fi\n\
               else\n\
                 printf '{{}}\\n'\n\
               fi\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
               sp=\"${{4#--https=}}\"\n\
               printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"serve\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
             exit 1\n",
            log = args_log.display(),
            state = state_file.display(),
            funnel = funnel_flag.display(),
        );
        write_test_script(&stub, &script);

        let manager = TailscaleServeManager::with_data_dir(Some(data_dir.clone()));
        manager.set_test_binary(Some(stub));

        manager
            .enable(Arc::clone(&state), 8443, 0)
            .await
            .expect("enable 8443");
        let owner_path = data_dir.join(TAILSCALE_OWNER_FILE);
        assert!(owner_path.is_file());
        let owner_before = fs::read_to_string(&owner_path).expect("read owner");

        fs::write(&funnel_flag, "1").expect("enable funnel");
        let disable_err = manager
            .disable(0)
            .await
            .expect_err("disable must return funnel error");
        assert_eq!(disable_err.code, "tailscale_funnel_enabled");
        assert!(owner_path.is_file());
        assert_eq!(
            fs::read_to_string(&owner_path).expect("owner preserved after disable"),
            owner_before
        );

        manager.shutdown().await;
        assert!(owner_path.is_file());
        assert_eq!(
            fs::read_to_string(&owner_path).expect("owner preserved after shutdown"),
            owner_before
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_tailscale_command_sets_term_dumb_when_missing_or_empty() {
        const CHILD_MARKER: &str = "AFDESK_TS_TERM_CHILD";
        const CHILD_OUT_PATH: &str = "AFDESK_TS_TERM_OUT";
        const CHILD_BIN_PATH: &str = "AFDESK_TS_TERM_BIN";

        if std::env::var_os(CHILD_MARKER).is_some() {
            let bin = PathBuf::from(std::env::var_os(CHILD_BIN_PATH).expect("child bin env"));
            let out_path = PathBuf::from(std::env::var_os(CHILD_OUT_PATH).expect("child out env"));
            let output = run_tailscale_command(&bin, &["status", "--json"], Duration::from_secs(2))
                .await
                .expect("run_tailscale_command in isolated env");
            assert_eq!(output.exit_code, Some(0));
            fs::write(&out_path, output.stdout.trim()).expect("write captured TERM");
            return;
        }

        let root = test_temp_dir("term-env");
        let stub = root.join("print-term.sh");
        write_test_script(&stub, "#!/bin/sh\nprintf '%s' \"${TERM:-__UNSET__}\"\n");

        let exe = std::env::current_exe().expect("current_exe");
        let test_name =
            "tailscale_serve::tests::run_tailscale_command_sets_term_dumb_when_missing_or_empty";
        let cases = [
            ("unset", None, "dumb"),
            ("empty", Some(""), "dumb"),
            ("preset", Some("xterm-256color"), "xterm-256color"),
        ];

        for (label, term_val, expected) in cases {
            let out_file = root.join(format!("term-{label}.txt"));
            let mut cmd = std::process::Command::new(&exe);
            cmd.arg("--exact")
                .arg(test_name)
                .arg("--nocapture")
                .env(CHILD_MARKER, "1")
                .env(CHILD_BIN_PATH, &stub)
                .env(CHILD_OUT_PATH, &out_file);
            match term_val {
                Some(v) => {
                    cmd.env("TERM", v);
                }
                None => {
                    cmd.env_remove("TERM");
                }
            }
            let status = cmd.status().expect("spawn isolated child test");
            assert!(status.success(), "isolated child test failed for {label}");
            let observed = fs::read_to_string(&out_file).expect("read captured TERM");
            assert_eq!(observed, expected, "TERM mismatch for case {label}");
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn enable_returns_actual_unavailable_error_instead_of_not_running() {
        let root = test_temp_dir("unavailable-error");
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            version: "0.7.10-ts-unit".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "inst-ts-unit".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(config, 0, None)
                .await
                .expect("server state"),
        );

        let gui_err_stub = bin_dir.join("tailscale-gui-err");
        write_test_script(
            &gui_err_stub,
            "#!/bin/sh\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf 'The Tailscale GUI failed to start: The operation couldn\\342\\200\\231t be completed. (Tailscale.CLIError error 3.)\\n'\n\
               exit 0\n\
             fi\n\
             exit 1\n",
        );

        let manager = TailscaleServeManager::with_data_dir(Some(data_dir));
        manager.set_test_binary(Some(gui_err_stub));

        let probe = manager.probe().await;
        assert_eq!(probe.backend_state, "Unavailable");
        assert_eq!(
            probe.error_code.as_deref(),
            Some("tailscale_status_invalid")
        );
        let probe_msg = probe.error_message.as_deref().unwrap_or("");
        assert!(probe_msg.contains("Tailscale GUI failed to start"));
        assert!(probe_msg.contains("Tailscale.CLIError error 3."));

        let err = manager
            .enable(Arc::clone(&state), 443, 0)
            .await
            .expect_err("enable must surface tailscale_status_invalid");
        assert_ne!(err.code, "tailscale_not_running");
        assert_eq!(err.code, "tailscale_status_invalid");
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert!(err.message.contains("Tailscale GUI failed to start"));
        assert!(err.message.contains("Tailscale.CLIError error 3."));

        let stderr_err_stub = bin_dir.join("tailscale-stderr-err");
        write_test_script(
            &stderr_err_stub,
            "#!/bin/sh\n\
             if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
               printf 'The Tailscale GUI failed to start: The operation couldn\\342\\200\\231t be completed. (Tailscale.CLIError error 3.)\\n' >&2\n\
               exit 1\n\
             fi\n\
             exit 1\n",
        );
        manager.set_test_binary(Some(stderr_err_stub));

        let failed_err = manager
            .enable(Arc::clone(&state), 443, 0)
            .await
            .expect_err("enable must surface tailscale_status_failed");
        assert_eq!(failed_err.code, "tailscale_status_failed");
        assert_eq!(failed_err.status, StatusCode::BAD_GATEWAY);
        assert!(failed_err.message.contains("Tailscale GUI failed to start"));
        assert!(failed_err.message.contains("Tailscale.CLIError error 3."));

        let timeout_err = TailscaleServeError::from_unavailable_probe(
            "tailscale_timeout",
            Some("Tailscale status check timed out."),
        );
        assert_eq!(timeout_err.code, "tailscale_timeout");
        assert_eq!(timeout_err.status, StatusCode::SERVICE_UNAVAILABLE);

        let _ = fs::remove_dir_all(&root);
    }
}
