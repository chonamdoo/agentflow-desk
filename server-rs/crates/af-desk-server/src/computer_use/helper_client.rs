use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;
pub use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

use crate::computer_use::protocol::{
    HELPER_BUNDLE_ID, HelperAuthRequest, HelperAuthResponse, HelperPermissionsStatus,
    HelperRpcRequest, HelperRpcResponse, PermissionPane, PermissionResetScope,
};

#[cfg(unix)]
use tokio::net::UnixStream;
#[cfg(unix)]
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

pub const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const STATUS_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_WIRE_LINE_BYTES: usize = 16 * 1024 * 1024;
const AUTH_LINE_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum HelperClientError {
    #[error("computer use helper binary not found")]
    HelperUnavailable,
    #[error("computer use unix socket helper is unsupported on this platform")]
    UnsupportedPlatform,
    #[error("failed to prepare helper runtime directory: {0}")]
    RuntimeSetup(String),
    #[error("failed to spawn helper process: {0}")]
    SpawnFailed(String),
    #[error("helper process exited before socket became ready: {0}")]
    EarlyExit(String),
    #[error("timed out waiting for helper socket to accept connections")]
    StartupTimeout,
    #[error("helper authentication failed: {0}")]
    Unauthorized(String),
    #[error("helper rpc cancelled before send: {0}")]
    CancelledBeforeSend(String),
    #[error("helper rpc cancelled after send: {0}")]
    CancelledAfterSend(String),
    #[error("helper rpc timed out after {0:?}")]
    Timeout(Duration),
    #[error("helper disconnected: {0}")]
    Disconnected(String),
    #[error("helper wire protocol error: {0}")]
    Protocol(String),
    #[error("helper rpc error ({code}): {message}")]
    Rpc { code: String, message: String },
}

#[derive(Debug, Clone)]
pub struct HelperSpawnConfig {
    pub helper_bin: PathBuf,
    pub allow_unsigned_peer: bool,
    pub rpc_timeout: Duration,
    pub startup_timeout: Duration,
}

impl HelperSpawnConfig {
    pub fn for_binary(helper_bin: PathBuf, rpc_timeout: Duration) -> Self {
        let allow_unsigned_peer = std::env::var("AF_COMPUTER_USE_ALLOW_UNSIGNED_PEER")
            .ok()
            .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
            .unwrap_or(cfg!(debug_assertions));
        Self {
            helper_bin,
            allow_unsigned_peer,
            rpc_timeout,
            startup_timeout: DEFAULT_STARTUP_TIMEOUT,
        }
    }
}

pub struct ManagedChildPid {
    pid: StdMutex<Option<u32>>,
}

impl ManagedChildPid {
    pub fn new(pid: Option<u32>) -> Self {
        Self {
            pid: StdMutex::new(pid),
        }
    }

    pub fn force_kill_if_live(&self) {
        let mut guard = self
            .pid
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pid) = guard.take() {
            force_kill_pid_out_of_band(pid);
        }
    }

    pub fn mark_reaped_or_signalling(&self) {
        let mut guard = self
            .pid
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }

    pub fn is_live(&self) -> bool {
        self.pid
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }
}

const HELPER_BUNDLE_REL_SEGMENTS: [&str; 4] =
    ["Helpers", "AgentFlowComputerUse.app", "Contents", "MacOS"];

fn helper_binary_under(base: &Path) -> PathBuf {
    let mut path = base.to_path_buf();
    for segment in HELPER_BUNDLE_REL_SEGMENTS {
        path.push(segment);
    }
    path.push("AgentFlowComputerUse");
    path
}

fn discover_helper_binary_from(
    env_override: Option<&Path>,
    exe_path: Option<&Path>,
    cwd: Option<&Path>,
    check_dev_paths: bool,
) -> Option<PathBuf> {
    if let Some(candidate) = env_override
        && candidate.is_file()
    {
        return Some(candidate.to_path_buf());
    }

    if let Some(exe_dir) = exe_path.and_then(Path::parent) {
        let mut bases = Vec::with_capacity(3);
        if let Some(grandparent) = exe_dir.parent().and_then(Path::parent) {
            bases.push(grandparent);
        }
        if let Some(parent) = exe_dir.parent() {
            bases.push(parent);
        }
        bases.push(exe_dir);
        for base in bases {
            let candidate = helper_binary_under(base);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if check_dev_paths && let Some(cwd_path) = cwd {
        let dev_relatives = [
            "native/computer-use-macos/.build/release/AgentFlowComputerUse",
            "native/computer-use-macos/.build/debug/AgentFlowComputerUse",
        ];
        for base in [Some(cwd_path), cwd_path.parent()].into_iter().flatten() {
            for rel in dev_relatives {
                let candidate = base.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

pub fn discover_helper_binary() -> Option<PathBuf> {
    let env_override = std::env::var("AF_COMPUTER_USE_HELPER_BIN")
        .ok()
        .map(|raw| raw.trim().to_string())
        .filter(|trimmed| !trimmed.is_empty())
        .map(PathBuf::from);
    let exe_path = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    discover_helper_binary_from(
        env_override.as_deref(),
        exe_path.as_deref(),
        cwd.as_deref(),
        cfg!(debug_assertions),
    )
}

pub fn current_platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "unknown"
    }
}

pub async fn probe_helper_permissions(helper_bin: &Path) -> Option<HelperPermissionsStatus> {
    let mut cmd = Command::new(helper_bin);
    crate::vault::scrub_child_command_env(&mut cmd);
    cmd.arg("--status")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(STATUS_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let first_line = text.lines().find(|line| !line.trim().is_empty())?;
    serde_json::from_str::<HelperPermissionsStatus>(first_line).ok()
}

pub async fn open_permissions_pane(
    helper_bin: Option<&Path>,
    pane: PermissionPane,
    dry_run: bool,
) -> Result<(), String> {
    if dry_run {
        return Ok(());
    }
    if let Some(bin) = helper_bin {
        let mut cmd = Command::new(bin);
        crate::vault::scrub_child_command_env(&mut cmd);
        cmd.arg("--permissions")
            .arg("--pane")
            .arg(pane.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let status = timeout(STATUS_PROBE_TIMEOUT, cmd.status())
            .await
            .map_err(|_| "timed out opening permissions pane".to_string())?
            .map_err(|err| format!("failed to launch helper permissions command: {err}"))?;
        if status.success() {
            return Ok(());
        }
    }

    if cfg!(target_os = "macos") {
        let url = match pane {
            PermissionPane::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            PermissionPane::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
        };
        let status = Command::new("open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(|err| format!("failed to open system settings: {err}"))?;
        if status.success() {
            return Ok(());
        }
        return Err(format!("open command exited with status {status}"));
    }

    Err("permission pane launch is only supported on macOS".to_string())
}

pub async fn reset_tcc_permissions(scope: PermissionResetScope, dry_run: bool) -> Vec<String> {
    let services: Vec<&str> = match scope {
        PermissionResetScope::Accessibility => vec!["Accessibility"],
        PermissionResetScope::ScreenRecording => vec!["ScreenCapture"],
        PermissionResetScope::All => vec!["Accessibility", "ScreenCapture"],
    };

    let mut commands = Vec::with_capacity(services.len());
    for service in services {
        commands.push(format!("tccutil reset {service} {HELPER_BUNDLE_ID}"));
        if !dry_run && cfg!(target_os = "macos") {
            let mut cmd = Command::new("tccutil");
            cmd.arg("reset")
                .arg(service)
                .arg(HELPER_BUNDLE_ID)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let _ = timeout(STATUS_PROBE_TIMEOUT, cmd.status()).await;
        }
    }
    commands
}

fn force_kill_pid_out_of_band(pid: u32) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .arg("-9")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

pub struct PreparedRuntimeFiles {
    pub runtime_dir: PathBuf,
    pub socket_path: PathBuf,
    pub token_path: PathBuf,
    pub token: String,
}

pub fn prepare_helper_runtime_files() -> Result<PreparedRuntimeFiles, HelperClientError> {
    let runtime_dir = std::env::temp_dir().join(format!("af-cu-{}", Uuid::new_v4().simple()));
    create_private_dir(&runtime_dir)?;

    let token = Uuid::new_v4().to_string();
    let token_path = runtime_dir.join("provider.token");
    if let Err(err) = write_private_token_file(&token_path, &token) {
        let _ = fs::remove_dir_all(&runtime_dir);
        return Err(err);
    }

    let socket_path = runtime_dir.join("provider.sock");
    Ok(PreparedRuntimeFiles {
        runtime_dir,
        socket_path,
        token_path,
        token,
    })
}

fn create_private_dir(path: &Path) -> Result<(), HelperClientError> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|err| HelperClientError::RuntimeSetup(err.to_string()))?;
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|err| HelperClientError::RuntimeSetup(err.to_string()))?;
    }
    Ok(())
}

fn write_private_token_file(path: &Path, token: &str) -> Result<(), HelperClientError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|err| HelperClientError::RuntimeSetup(err.to_string()))?;
    file.write_all(token.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.flush())
        .map_err(|err| HelperClientError::RuntimeSetup(err.to_string()))?;
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|err| HelperClientError::RuntimeSetup(err.to_string()))?;
    }
    Ok(())
}

#[cfg(unix)]
async fn read_bounded_line(
    reader: &mut BufReader<OwnedReadHalf>,
    max_bytes: usize,
) -> Result<Option<String>, HelperClientError> {
    let mut buf = Vec::new();
    loop {
        let chunk = reader
            .fill_buf()
            .await
            .map_err(|err| HelperClientError::Disconnected(err.to_string()))?;
        if chunk.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            let text = String::from_utf8(buf)
                .map_err(|err| HelperClientError::Protocol(err.to_string()))?;
            return Ok(Some(text));
        }
        if let Some(newline_idx) = chunk.iter().position(|&b| b == b'\n') {
            let take_len = newline_idx + 1;
            if buf.len() + take_len > max_bytes {
                return Err(HelperClientError::Protocol(
                    "helper response line exceeded size limit".to_string(),
                ));
            }
            buf.extend_from_slice(&chunk[..newline_idx]);
            reader.consume(take_len);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let text = String::from_utf8(buf)
                .map_err(|err| HelperClientError::Protocol(err.to_string()))?;
            return Ok(Some(text));
        }
        if buf.len() + chunk.len() > max_bytes {
            return Err(HelperClientError::Protocol(
                "helper response line exceeded size limit".to_string(),
            ));
        }
        buf.extend_from_slice(chunk);
        let consumed = chunk.len();
        reader.consume(consumed);
    }
}

#[cfg(unix)]
pub struct HelperClient {
    child: Child,
    managed_pid: Arc<ManagedChildPid>,
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    runtime_dir: PathBuf,
    rpc_timeout: Duration,
    alive: bool,
    stream_dirty: bool,
}

#[cfg(not(unix))]
pub struct HelperClient {
    managed_pid: Arc<ManagedChildPid>,
    runtime_dir: PathBuf,
}

impl HelperClient {
    #[cfg(unix)]
    pub async fn spawn_and_connect(config: &HelperSpawnConfig) -> Result<Self, HelperClientError> {
        let files = prepare_helper_runtime_files()?;
        let mut cmd = Command::new(&config.helper_bin);
        crate::vault::scrub_child_command_env(&mut cmd);
        cmd.arg("--agent")
            .arg(&files.socket_path)
            .arg("--token-file")
            .arg(&files.token_path);
        if config.allow_unsigned_peer {
            cmd.arg("--allow-unsigned-peer");
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                let _ = fs::remove_dir_all(&files.runtime_dir);
                return Err(HelperClientError::SpawnFailed(err.to_string()));
            }
        };

        let deadline = Instant::now() + config.startup_timeout;
        let stream = loop {
            if let Ok(Some(status)) = child.try_wait() {
                let _ = fs::remove_dir_all(&files.runtime_dir);
                return Err(HelperClientError::EarlyExit(status.to_string()));
            }
            match UnixStream::connect(&files.socket_path).await {
                Ok(stream) => break stream,
                Err(_) => {
                    if Instant::now() >= deadline {
                        let _ = child.start_kill();
                        let _ = timeout(Duration::from_secs(1), child.wait()).await;
                        let _ = fs::remove_dir_all(&files.runtime_dir);
                        return Err(HelperClientError::StartupTimeout);
                    }
                    sleep(Duration::from_millis(25)).await;
                }
            }
        };

        let managed_pid = Arc::new(ManagedChildPid::new(child.id()));
        let (read_half, write_half) = stream.into_split();
        let mut client = Self {
            child,
            managed_pid,
            reader: BufReader::new(read_half),
            writer: write_half,
            runtime_dir: files.runtime_dir,
            rpc_timeout: config.rpc_timeout,
            alive: true,
            stream_dirty: false,
        };

        if let Err(err) = client.authenticate(&files.token).await {
            client.terminate().await;
            return Err(err);
        }

        Ok(client)
    }

    #[cfg(not(unix))]
    pub async fn spawn_and_connect(_config: &HelperSpawnConfig) -> Result<Self, HelperClientError> {
        Err(HelperClientError::UnsupportedPlatform)
    }

    #[cfg(unix)]
    async fn authenticate(&mut self, token: &str) -> Result<(), HelperClientError> {
        let req = HelperAuthRequest {
            auth: token.to_string(),
        };
        let mut line = serde_json::to_string(&req)
            .map_err(|err| HelperClientError::Protocol(err.to_string()))?;
        line.push('\n');

        let io_fut = async {
            self.writer
                .write_all(line.as_bytes())
                .await
                .map_err(|err| HelperClientError::Disconnected(err.to_string()))?;
            self.writer
                .flush()
                .await
                .map_err(|err| HelperClientError::Disconnected(err.to_string()))?;
            read_bounded_line(&mut self.reader, AUTH_LINE_MAX_BYTES).await
        };

        let maybe_resp = timeout(self.rpc_timeout, io_fut)
            .await
            .map_err(|_| HelperClientError::Timeout(self.rpc_timeout))??;

        let Some(raw) = maybe_resp else {
            return Err(HelperClientError::Unauthorized(
                "helper closed connection during auth".to_string(),
            ));
        };

        let parsed: HelperAuthResponse = serde_json::from_str(&raw)
            .map_err(|err| HelperClientError::Protocol(err.to_string()))?;
        if parsed.ok && parsed.ready == Some(true) {
            return Ok(());
        }
        let msg = parsed
            .error
            .map(|e| format!("{}: {}", e.code, e.message))
            .unwrap_or_else(|| "helper rejected auth handshake".to_string());
        Err(HelperClientError::Unauthorized(msg))
    }

    #[cfg(unix)]
    pub async fn call_cancellable(
        &mut self,
        method: &str,
        params: Value,
        slot_cancel: &mut watch::Receiver<Option<String>>,
        bot_cancel: &mut watch::Receiver<Option<String>>,
    ) -> Result<Value, HelperClientError> {
        if !self.alive || self.stream_dirty {
            self.terminate().await;
            return Err(HelperClientError::Disconnected(
                "helper session requires reconnect".to_string(),
            ));
        }
        let initial_slot_cancel = slot_cancel.borrow().clone();
        if let Some(reason) = initial_slot_cancel {
            self.terminate().await;
            return Err(HelperClientError::CancelledBeforeSend(reason));
        }
        let initial_bot_cancel = bot_cancel.borrow().clone();
        if let Some(reason) = initial_bot_cancel {
            self.terminate().await;
            return Err(HelperClientError::CancelledBeforeSend(reason));
        }

        let req_id = Uuid::new_v4().to_string();
        let req = HelperRpcRequest {
            id: req_id.clone(),
            method: method.to_string(),
            params,
        };
        let mut payload = serde_json::to_string(&req)
            .map_err(|err| HelperClientError::Protocol(err.to_string()))?;
        payload.push('\n');

        self.stream_dirty = true;
        let rpc_timeout = self.rpc_timeout;
        let deadline = Instant::now() + rpc_timeout;

        let write_fut = async {
            self.writer
                .write_all(payload.as_bytes())
                .await
                .map_err(|err| HelperClientError::Disconnected(err.to_string()))?;
            self.writer
                .flush()
                .await
                .map_err(|err| HelperClientError::Disconnected(err.to_string()))
        };

        tokio::select! {
            biased;
            res = slot_cancel.changed() => {
                let reason = if res.is_ok() {
                    let current = slot_cancel.borrow().clone();
                    current.unwrap_or_else(|| "estop_active".to_string())
                } else {
                    "estop_active".to_string()
                };
                self.terminate().await;
                return Err(HelperClientError::CancelledAfterSend(reason));
            }
            res = bot_cancel.changed() => {
                let reason = if res.is_ok() {
                    let current = bot_cancel.borrow().clone();
                    current.unwrap_or_else(|| "user_takeover_active".to_string())
                } else {
                    "user_takeover_active".to_string()
                };
                self.terminate().await;
                return Err(HelperClientError::CancelledAfterSend(reason));
            }
            _ = tokio::time::sleep_until(deadline) => {
                self.terminate().await;
                return Err(HelperClientError::Timeout(rpc_timeout));
            }
            write_res = write_fut => {
                if let Err(err) = write_res {
                    self.terminate().await;
                    return Err(err);
                }
            }
        }

        let raw_opt = tokio::select! {
            biased;
            res = slot_cancel.changed() => {
                let reason = if res.is_ok() {
                    let current = slot_cancel.borrow().clone();
                    current.unwrap_or_else(|| "estop_active".to_string())
                } else {
                    "estop_active".to_string()
                };
                self.terminate().await;
                return Err(HelperClientError::CancelledAfterSend(reason));
            }
            res = bot_cancel.changed() => {
                let reason = if res.is_ok() {
                    let current = bot_cancel.borrow().clone();
                    current.unwrap_or_else(|| "user_takeover_active".to_string())
                } else {
                    "user_takeover_active".to_string()
                };
                self.terminate().await;
                return Err(HelperClientError::CancelledAfterSend(reason));
            }
            _ = tokio::time::sleep_until(deadline) => {
                self.terminate().await;
                return Err(HelperClientError::Timeout(rpc_timeout));
            }
            io_res = read_bounded_line(&mut self.reader, MAX_WIRE_LINE_BYTES) => {
                match io_res {
                    Ok(line) => line,
                    Err(err) => {
                        self.terminate().await;
                        return Err(err);
                    }
                }
            }
        };

        let Some(raw) = raw_opt else {
            self.terminate().await;
            return Err(HelperClientError::Disconnected(
                "helper closed socket unexpectedly".to_string(),
            ));
        };

        let resp: HelperRpcResponse = match serde_json::from_str(&raw) {
            Ok(parsed) => parsed,
            Err(err) => {
                self.terminate().await;
                return Err(HelperClientError::Protocol(err.to_string()));
            }
        };
        if resp.id != req_id {
            self.terminate().await;
            return Err(HelperClientError::Protocol(format!(
                "mismatched rpc response id: expected {req_id}, got {}",
                resp.id
            )));
        }
        self.stream_dirty = false;
        if resp.ok {
            Ok(resp.result.unwrap_or_else(|| serde_json::json!({})))
        } else {
            let err = resp
                .error
                .unwrap_or(crate::computer_use::protocol::HelperRpcError {
                    code: "internal_error".to_string(),
                    message: "helper returned unspecified error".to_string(),
                });
            Err(HelperClientError::Rpc {
                code: err.code,
                message: err.message,
            })
        }
    }

    #[cfg(not(unix))]
    pub async fn call_cancellable(
        &mut self,
        _method: &str,
        _params: Value,
        _slot_cancel: &mut watch::Receiver<Option<String>>,
        _bot_cancel: &mut watch::Receiver<Option<String>>,
    ) -> Result<Value, HelperClientError> {
        Err(HelperClientError::UnsupportedPlatform)
    }

    #[cfg(unix)]
    pub fn is_alive(&mut self) -> bool {
        if !self.alive || self.stream_dirty {
            return false;
        }
        let mut guard = self
            .managed_pid
            .pid
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            self.alive = false;
            return false;
        }
        match self.child.try_wait() {
            Ok(None) => true,
            _ => {
                *guard = None;
                self.alive = false;
                false
            }
        }
    }

    #[cfg(not(unix))]
    pub fn is_alive(&mut self) -> bool {
        false
    }

    pub fn managed_pid(&self) -> Arc<ManagedChildPid> {
        Arc::clone(&self.managed_pid)
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    #[cfg(unix)]
    pub async fn terminate(&mut self) {
        self.alive = false;
        self.stream_dirty = true;
        {
            let mut guard = self
                .managed_pid
                .pid
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.take().is_some() {
                let _ = self.child.start_kill();
            }
        }
        let _ = timeout(Duration::from_secs(1), self.child.wait()).await;
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }

    #[cfg(not(unix))]
    pub async fn terminate(&mut self) {
        self.managed_pid.mark_reaped_or_signalling();
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }
}

impl Drop for HelperClient {
    fn drop(&mut self) {
        self.managed_pid.mark_reaped_or_signalling();
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_helper_binary_finds_contents_helpers_from_resources_bin_server() {
        let root =
            std::env::temp_dir().join(format!("af-helper-discover-{}", Uuid::new_v4().simple()));
        let server_exe = root
            .join("AgentFlow.app")
            .join("Contents")
            .join("Resources")
            .join("bin")
            .join("af-desk-server");
        let helper_bin = root
            .join("AgentFlow.app")
            .join("Contents")
            .join("Helpers")
            .join("AgentFlowComputerUse.app")
            .join("Contents")
            .join("MacOS")
            .join("AgentFlowComputerUse");
        fs::create_dir_all(server_exe.parent().unwrap()).unwrap();
        fs::create_dir_all(helper_bin.parent().unwrap()).unwrap();
        fs::write(&server_exe, b"server").unwrap();
        fs::write(&helper_bin, b"helper").unwrap();

        let found = discover_helper_binary_from(None, Some(&server_exe), None, false);
        assert_eq!(found, Some(helper_bin));

        let _ = fs::remove_dir_all(&root);
    }
}
