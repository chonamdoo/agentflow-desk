use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use http::StatusCode;
use serde::Serialize;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, watch};
use url::Url;

use crate::auth::IngressMode;
use crate::server::{MAX_CONCURRENT_CONNECTIONS, ServerState, serve_tailscale_ingress};

pub const DEFAULT_TAILSCALE_SERVE_PORT: u16 = 443;
const TAILSCALE_COMMAND_TIMEOUT: Duration = Duration::from_millis(3500);
const TAILSCALE_SERVE_TIMEOUT: Duration = Duration::from_millis(15000);
const TAILSCALE_PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const MAX_CLI_OUTPUT_BYTES: usize = 512 * 1024;
const TAILSCALE_BIN_ENV: &str = "AFDESK_TAILSCALE_BIN";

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
}

struct ActiveServeHandle {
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
}

pub struct TailscaleServeManager {
    transition_lock: AsyncMutex<()>,
    runtime: StdMutex<ServeRuntime>,
    test_bin: StdMutex<Option<PathBuf>>,
}

impl Default for TailscaleServeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TailscaleServeManager {
    pub fn new() -> Self {
        Self {
            transition_lock: AsyncMutex::new(()),
            runtime: StdMutex::new(ServeRuntime::default()),
            test_bin: StdMutex::new(None),
        }
    }

    pub fn set_test_binary(&self, bin: Option<PathBuf>) {
        if let Ok(mut guard) = self.test_bin.lock() {
            *guard = bin;
        }
    }

    fn resolve_bin(&self) -> Option<PathBuf> {
        if let Ok(guard) = self.test_bin.lock()
            && let Some(ref path) = *guard
        {
            return is_executable_file(path).then(|| path.clone());
        }
        discover_tailscale_bin()
    }

    pub fn is_enabled(&self) -> bool {
        self.runtime
            .lock()
            .ok()
            .is_some_and(|g| g.active.is_some())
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
        let out = run_tailscale_command(bin, &["status", "--json"], TAILSCALE_COMMAND_TIMEOUT).await;
        match out {
            Ok(cmd) if cmd.timed_out => unconfigured_probe(
                true,
                "Unavailable",
                "tailscale_timeout",
                "Tailscale status check timed out.",
            ),
            Ok(cmd) if cmd.exit_code != Some(0) => {
                let diag = classify_stderr(&cmd.stderr);
                let (code, backend_state, msg) = match diag {
                    StderrDiag::NotLoggedIn => (
                        "tailscale_needs_login",
                        "NeedsLogin",
                        "Tailscale requires sign-in on this machine.",
                    ),
                    StderrDiag::NotRunning => (
                        "tailscale_not_running",
                        "Stopped",
                        "Tailscale daemon is not running.",
                    ),
                    _ => (
                        "tailscale_status_failed",
                        "Unavailable",
                        "Failed to query Tailscale status.",
                    ),
                };
                unconfigured_probe(true, backend_state, code, msg)
            }
            Ok(cmd) => parse_status_json(&cmd.stdout),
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
        if let Ok(guard) = self.runtime.lock()
            && let Some(ref active) = guard.active
        {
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
                host: Some(active.expected_host.clone()),
                magic_dns_name: Some(active.magic_dns_host.clone()),
                dns_name: Some(active.magic_dns_host.clone()),
                base_url: Some(active.base_url.clone()),
                serve_port: active.serve_port,
                ts_ingress_port: Some(active.ingress_port),
                tailscale_ips: active.tailscale_ips.clone(),
                https_serve_enabled: true,
                paired_device_count,
                last_error: guard.last_error.clone(),
            };
        }

        let probe = self.probe().await;
        let last_error = self.runtime.lock().ok().and_then(|mut g| {
            if let Some(ref err) = g.last_error
                && is_error_resolved_by_probe(&err.code, &probe)
            {
                g.last_error = None;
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
        if serve_port == 0 {
            return Err(TailscaleServeError::new(
                StatusCode::BAD_REQUEST,
                "invalid_serve_port",
                "servePort must be between 1 and 65535.",
            ));
        }

        let already_active = self
            .runtime
            .lock()
            .ok()
            .and_then(|guard| guard.active.as_ref().map(|a| a.serve_port == serve_port && !a.task.is_finished()))
            .unwrap_or(false);
        if already_active {
            return Ok(self.status(paired_device_count, false).await);
        }

        self.teardown_active().await;

        let res = self
            .enable_inner(server_state, serve_port, paired_device_count)
            .await;
        if let Err(ref err) = res
            && let Ok(mut guard) = self.runtime.lock()
        {
            guard.last_error = Some(TailscaleLastError {
                code: err.code.to_string(),
                message: err.message.clone(),
            });
        }
        res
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
            if let Ok(cmd) =
                run_tailscale_command(&bin, &["up"], TAILSCALE_SERVE_TIMEOUT).await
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

        let holder = check_serve_root_holder(&bin, &magic_dns_host, serve_port, Some(ingress_port)).await;
        match holder {
            ServeRootHolder::Other => return Err(TailscaleServeError::route_in_use(serve_port)),
            ServeRootHolder::Unreadable => {
                return Err(TailscaleServeError::status_unreadable(serve_port));
            }
            ServeRootHolder::None | ServeRootHolder::Ours | ServeRootHolder::Dead => {}
        }

        let expected_host = format_tailscale_host(&magic_dns_host, serve_port);
        let base_url = format!("https://{expected_host}");
        let (stop_tx, stop_rx) = watch::channel(false);
        let ingress_mode = IngressMode::TailscaleServe {
            host: expected_host.clone(),
        };
        let task = tokio::spawn(serve_tailscale_ingress(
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
            TAILSCALE_SERVE_TIMEOUT,
        )
        .await;

        let failed_msg = match cmd_res {
            Ok(cmd) if cmd.timed_out => {
                let _ = run_tailscale_command(
                    &bin,
                    &["serve", &serve_port_arg, "off"],
                    TAILSCALE_SERVE_TIMEOUT,
                )
                .await;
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
            return Err(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_serve_failed",
                msg,
            ));
        }

        if let Ok(mut guard) = self.runtime.lock() {
            guard.last_error = None;
            guard.active = Some(ActiveServeHandle {
                magic_dns_host,
                expected_host,
                base_url,
                serve_port,
                ingress_port,
                tailscale_ips: probe.tailscale_ips,
                stop_tx,
                task,
            });
        }

        Ok(self.status(paired_device_count, false).await)
    }

    pub async fn disable(&self, paired_device_count: u32) -> Result<TailscaleStatus, TailscaleServeError> {
        let _guard = self.transition_lock.lock().await;
        let err_opt = self.teardown_active().await;
        if let Some(err) = err_opt {
            if let Ok(mut guard) = self.runtime.lock() {
                guard.last_error = Some(TailscaleLastError {
                    code: err.code.to_string(),
                    message: err.message.clone(),
                });
            }
            return Err(err);
        }
        if let Ok(mut guard) = self.runtime.lock() {
            guard.last_error = None;
        }
        Ok(self.status(paired_device_count, false).await)
    }

    pub async fn shutdown(&self) {
        let _guard = self.transition_lock.lock().await;
        let _ = self.teardown_active().await;
    }

    async fn teardown_active(&self) -> Option<TailscaleServeError> {
        let taken = self
            .runtime
            .lock()
            .ok()
            .and_then(|mut guard| guard.active.take());
        let mut handle = taken?;

        let _ = handle.stop_tx.send(true);
        handle.task.abort();

        let bin = self.resolve_bin()?;
        let serve_port_arg = format!("--https={}", handle.serve_port);
        let cmd_res = run_tailscale_command(
            &bin,
            &["serve", &serve_port_arg, "off"],
            TAILSCALE_SERVE_TIMEOUT,
        )
        .await;
        let _ = &mut handle;

        match cmd_res {
            Ok(cmd) if !cmd.timed_out && cmd.exit_code == Some(0) => None,
            Ok(cmd) if classify_stderr(&cmd.stderr) == StderrDiag::NoExistingHandler => None,
            Ok(cmd) if cmd.timed_out => Some(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_disable_serve_failed",
                "Timed out while turning off Tailscale Serve.",
            )),
            Ok(cmd) => Some(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_disable_serve_failed",
                format!(
                    "Failed to remove Tailscale Serve route: {}",
                    cmd.stderr.trim()
                ),
            )),
            Err(err) => Some(TailscaleServeError::new(
                StatusCode::BAD_GATEWAY,
                "tailscale_disable_serve_failed",
                format!("Failed to invoke tailscale serve off: {err}"),
            )),
        }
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
        | "tailscale_status_failed" => probe.running,
        "tailscale_magicdns_missing" => probe.dns_name.is_some(),
        "tailscale_https_disabled" => probe.https_serve_enabled,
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
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;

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

pub fn parse_status_json(json_text: &str) -> TailscaleProbeResult {
    let Ok(root) = serde_json::from_str::<Value>(json_text) else {
        return unconfigured_probe(
            true,
            "Unavailable",
            "tailscale_status_invalid",
            "Tailscale status returned unreadable JSON.",
        );
    };
    let Some(root_obj) = root.as_object() else {
        return unconfigured_probe(
            true,
            "Unavailable",
            "tailscale_status_invalid",
            "Tailscale status payload is malformed.",
        );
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
    let host = magic_dns_name.trim().trim_end_matches('.').to_ascii_lowercase();
    if serve_port == DEFAULT_TAILSCALE_SERVE_PORT {
        host
    } else {
        format!("{host}:{serve_port}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServeRootHolder {
    None,
    Ours,
    Dead,
    Other,
    Unreadable,
}

async fn check_serve_root_holder(
    bin: &Path,
    magic_dns_host: &str,
    serve_port: u16,
    our_ingress_port: Option<u16>,
) -> ServeRootHolder {
    let Ok(cmd) = run_tailscale_command(bin, &["serve", "status", "--json"], TAILSCALE_COMMAND_TIMEOUT).await
    else {
        return ServeRootHolder::Unreadable;
    };
    if cmd.timed_out || cmd.exit_code != Some(0) {
        if classify_stderr(&cmd.stderr) == StderrDiag::NoExistingHandler {
            return ServeRootHolder::None;
        }
        return ServeRootHolder::Unreadable;
    }
    parse_serve_root_holder(&cmd.stdout, magic_dns_host, serve_port, our_ingress_port).await
}

async fn parse_serve_root_holder(
    json_text: &str,
    magic_dns_host: &str,
    serve_port: u16,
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

    let web = rec.get("Web").and_then(Value::as_object);
    let tcp = rec.get("TCP").and_then(Value::as_object);
    if web.is_none() && tcp.is_none() {
        return ServeRootHolder::None;
    }

    let port_key = serve_port.to_string();
    if let Some(tcp_entry) = tcp.and_then(|t| t.get(&port_key)).and_then(Value::as_object)
        && (tcp_entry.contains_key("TCPForward") || tcp_entry.contains_key("TerminateTLS"))
    {
        return ServeRootHolder::Other;
    }

    let Some(web_map) = web else {
        return ServeRootHolder::None;
    };
    let expected_key = format!(
        "{}:{serve_port}",
        magic_dns_host.trim().trim_end_matches('.').to_ascii_lowercase()
    );
    let Some((_, entry)) = web_map
        .iter()
        .find(|(k, _)| k.to_ascii_lowercase() == expected_key)
    else {
        return ServeRootHolder::None;
    };
    let Some(handlers) = entry.get("Handlers").and_then(Value::as_object) else {
        return ServeRootHolder::Unreadable;
    };
    let Some(root_handler) = handlers.get("/") else {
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
    let Some(proxy_port) = parse_loopback_proxy_port(proxy) else {
        return ServeRootHolder::Other;
    };
    if our_ingress_port == Some(proxy_port) {
        return ServeRootHolder::Ours;
    }
    if is_loopback_port_alive(proxy_port).await {
        ServeRootHolder::Other
    } else {
        ServeRootHolder::Dead
    }
}

fn parse_loopback_proxy_port(proxy_target: &str) -> Option<u16> {
    let parsed = Url::parse(proxy_target).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?;
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return None;
    }
    parsed.port()
}

async fn is_loopback_port_alive(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    matches!(
        tokio::time::timeout(TAILSCALE_PORT_PROBE_TIMEOUT, TcpStream::connect(addr)).await,
        Ok(Ok(_))
    )
}
