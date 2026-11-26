use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::client::DeskClient;
use crate::config::DeskConfig;
use crate::error::DeskError;

const DEFAULT_BINDINGS_FILENAME: &str = "gpui-pty-bindings.json";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerLockFile {
    pid: u32,
    port: u16,
    version: String,
    started_at: String,
}

/// Discovered local AgentFlow Desk server metadata and validated client configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct DiscoveredDesk {
    pub config: DeskConfig,
    pub home_dir: PathBuf,
    pub server_pid: u32,
    pub server_version: String,
    pub started_at: String,
    pub default_state_file: PathBuf,
}

impl fmt::Debug for DiscoveredDesk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveredDesk")
            .field("config", &self.config)
            .field("home_dir", &self.home_dir)
            .field("server_pid", &self.server_pid)
            .field("server_version", &self.server_version)
            .field("started_at", &self.started_at)
            .field("default_state_file", &self.default_state_file)
            .finish()
    }
}

/// Resolves the Desk data directory matching `app/apps/server/src/paths.ts` (`resolveHome`).
pub fn resolve_desk_home(explicit: Option<&Path>) -> Result<PathBuf, DeskError> {
    let afdesk_env = std::env::var_os("AFDESK_HOME").map(PathBuf::from);
    let codeden_env = std::env::var_os("CODEDEN_HOME").map(PathBuf::from);
    let user_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);

    resolve_desk_home_with(
        explicit,
        afdesk_env.as_deref(),
        codeden_env.as_deref(),
        user_home.as_deref(),
    )
}

/// Pure helper resolving Desk home directory from explicit path, env overrides, and user home.
pub fn resolve_desk_home_with(
    explicit: Option<&Path>,
    afdesk_home_env: Option<&Path>,
    codeden_home_env: Option<&Path>,
    user_home: Option<&Path>,
) -> Result<PathBuf, DeskError> {
    if let Some(path) = non_empty_path(explicit) {
        return absolutize(path);
    }
    if let Some(path) = non_empty_path(afdesk_home_env) {
        return absolutize(path);
    }
    if let Some(path) = non_empty_path(codeden_home_env) {
        return absolutize(path);
    }
    let home = user_home.ok_or_else(|| {
        DeskError::InvalidConfig(
            "cannot resolve Desk home directory: HOME environment variable is unset".to_string(),
        )
    })?;
    let preferred = home.join(".agentflow-desk");
    let legacy = home.join(".codeden");
    if !preferred.exists() && legacy.exists() {
        Ok(legacy)
    } else {
        Ok(preferred)
    }
}

/// Discovers a running local Desk server from `<home>/server.json` and `<home>/install-token`
/// and verifies live reachability via `GET /api/health`.
pub async fn discover_local_desk(explicit_home: Option<&Path>) -> Result<DiscoveredDesk, DeskError> {
    let home_dir = resolve_desk_home(explicit_home)?;
    let lock_path = home_dir.join("server.json");
    let lock_raw = fs::read_to_string(&lock_path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            DeskError::Transport(format!(
                "no running Desk server found (missing {})",
                lock_path.display()
            ))
        } else {
            DeskError::Io(err)
        }
    })?;

    let lock: ServerLockFile = serde_json::from_str(&lock_raw)?;
    if lock.port == 0 {
        return Err(DeskError::InvalidConfig(format!(
            "invalid port 0 in {}",
            lock_path.display()
        )));
    }
    if lock.pid == 0 {
        return Err(DeskError::Transport(format!(
            "invalid server PID 0 in {}",
            lock_path.display()
        )));
    }

    let pid = lock.pid;
    tokio::task::spawn_blocking(move || verify_server_pid_owned(pid))
        .await
        .map_err(|err| DeskError::Transport(format!("failed to verify server PID {pid}: {err}")))??;

    let base_url = format!("http://127.0.0.1:{}", lock.port);
    let health = DeskClient::probe_health(&base_url).await?;
    if !health.ok {
        return Err(DeskError::Transport(format!(
            "Desk server at {base_url} reported ok=false"
        )));
    }

    let token_path = home_dir.join("install-token");
    let default_state_file = home_dir.join(DEFAULT_BINDINGS_FILENAME);
    let config = DeskConfig::from_token_file(&base_url, &token_path)?
        .with_pty_bindings_path(&default_state_file)?;

    Ok(DiscoveredDesk {
        config,
        home_dir,
        server_pid: lock.pid,
        server_version: if health.version.is_empty() {
            lock.version
        } else {
            health.version
        },
        started_at: lock.started_at,
        default_state_file,
    })
}

fn non_empty_path(path: Option<&Path>) -> Option<&Path> {
    path.filter(|p| !p.as_os_str().is_empty())
}

fn absolutize(path: &Path) -> Result<PathBuf, DeskError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

#[cfg(unix)]
fn verify_server_pid_owned(pid: u32) -> Result<(), DeskError> {
    let self_uid_out = std::process::Command::new("id")
        .arg("-u")
        .output()
        .map_err(|err| DeskError::Transport(format!("failed to resolve current uid: {err}")))?;
    if !self_uid_out.status.success() {
        return Err(DeskError::Transport(
            "failed to resolve current uid via `id -u`".to_string(),
        ));
    }
    let self_uid: u32 = String::from_utf8_lossy(&self_uid_out.stdout)
        .trim()
        .parse()
        .map_err(|err| DeskError::Transport(format!("invalid current uid output: {err}")))?;

    let ps_out = std::process::Command::new("ps")
        .args(["-o", "uid=", "-p", &pid.to_string()])
        .output()
        .map_err(|err| DeskError::Transport(format!("failed to inspect server PID {pid}: {err}")))?;
    if !ps_out.status.success() {
        return Err(DeskError::Transport(format!(
            "Desk server PID {pid} is not running"
        )));
    }
    let uid_text = String::from_utf8_lossy(&ps_out.stdout);
    let trimmed_uid = uid_text.trim();
    if trimmed_uid.is_empty() {
        return Err(DeskError::Transport(format!(
            "Desk server PID {pid} is not running"
        )));
    }
    let proc_uid: u32 = trimmed_uid.parse().map_err(|err| {
        DeskError::Transport(format!("invalid process uid for PID {pid}: {err}"))
    })?;
    if proc_uid != self_uid {
        return Err(DeskError::Transport(format!(
            "Desk server PID {pid} is owned by uid {proc_uid}, expected {self_uid}"
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify_server_pid_owned(_pid: u32) -> Result<(), DeskError> {
    Ok(())
}
