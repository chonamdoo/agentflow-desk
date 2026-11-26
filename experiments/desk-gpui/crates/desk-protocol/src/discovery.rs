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

    let base_url = format!("http://127.0.0.1:{}", lock.port);
    let token_path = home_dir.join("install-token");
    let default_state_file = home_dir.join(DEFAULT_BINDINGS_FILENAME);
    let config = DeskConfig::from_token_file(&base_url, &token_path)?
        .with_pty_bindings_path(&default_state_file)?;

    let client = DeskClient::new(config.clone())?;
    let health = client.health().await?;
    if !health.ok {
        return Err(DeskError::Transport(format!(
            "Desk server at {base_url} reported ok=false"
        )));
    }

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
