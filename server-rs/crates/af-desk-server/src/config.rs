use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use thiserror::Error;

pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_VERSION: &str = "0.7.10";
pub const TOKEN_ENV_VAR: &str = "AFDESK_TOKEN";
pub const DEFAULT_HOST_MODE_FILE: &str = "/run/afdesk/mode";
pub const HOST_MODE_FILE_ENV_VAR: &str = "AFDESK_HOST_MODE_FILE";
pub const LOCK_HOME_ENV_VAR: &str = "AFDESK_LOCK_HOME";
pub const AFDESK_HOME_ENV_VAR: &str = "AFDESK_HOME";
pub const CODEDEN_HOME_ENV_VAR: &str = "CODEDEN_HOME";
pub const LEGACY_HOME_ENV_VAR: &str = "AFDESK_LEGACY_HOME";
pub const MIN_TOKEN_CHARS: usize = 32;

static INSTANCE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostMode {
    Normal,
    BootHold,
    Quarantine,
    Adopting,
}

impl HostMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::BootHold => "boot-hold",
            Self::Quarantine => "quarantine",
            Self::Adopting => "adopting",
        }
    }
}

impl FromStr for HostMode {
    type Err = ConfigError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "normal" => Ok(Self::Normal),
            "boot-hold" => Ok(Self::BootHold),
            "quarantine" => Ok(Self::Quarantine),
            "adopting" => Ok(Self::Adopting),
            other => Err(ConfigError::InvalidHostMode(other.to_string())),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub version: String,
    pub host_mode: HostMode,
    pub headless_host: bool,
    pub instance_id: String,
    pub legacy_upstream: Option<String>,
    pub shadow_log: Option<PathBuf>,
    pub allowed_origins: Vec<String>,
    pub resume_cmd: Option<String>,
    pub lock_home: PathBuf,
    pub legacy_home: Option<PathBuf>,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("missing required argument: {0}")]
    MissingRequired(&'static str),
    #[error("missing value for flag: {0}")]
    MissingValue(String),
    #[error("unknown argument: {0}")]
    UnknownArgument(String),
    #[error("invalid port: {0}")]
    InvalidPort(String),
    #[error("invalid host mode '{0}': expected normal|boot-hold|quarantine|adopting")]
    InvalidHostMode(String),
    #[error("refusing to start in host mode '{0}'")]
    RefusedHostMode(String),
    #[error("boot-hold mode requires --headless-host")]
    BootHoldRequiresHeadless,
    #[error("explicit --host-mode '{explicit}' conflicts with host mode file '{file_mode}'")]
    HostModeConflict {
        explicit: String,
        file_mode: String,
    },
    #[error("token file '{0}' must be a regular file")]
    TokenFileNotRegular(String),
    #[error("token file '{0}' permissions must be 0600")]
    TokenFilePermissions(String),
    #[error("failed to read token file '{path}': {source}")]
    TokenFileRead {
        path: String,
        source: std::io::Error,
    },
    #[error("failed to read host mode file '{path}': {source}")]
    ModeFileRead {
        path: String,
        source: std::io::Error,
    },
    #[error("token must be at least {MIN_TOKEN_CHARS} characters")]
    TokenTooShort,
    #[error("install token must not start with reserved prefix 'cds_'")]
    ReservedTokenPrefix,
    #[error("missing required lock home: pass --lock-home or set AFDESK_LOCK_HOME / AFDESK_HOME / CODEDEN_HOME")]
    MissingLockHome,
    #[error("--legacy-upstream requires dedicated --lock-home or AFDESK_LOCK_HOME")]
    MissingStranglerLockHome,
    #[error("--legacy-upstream cannot share lock home with TS data home")]
    StranglerLockHomeSharesTsHome,
    #[error("--resume-cmd cannot be combined with --legacy-upstream")]
    ResumeCmdWithLegacyUpstream,
}

impl Config {
    pub fn from_args<I>(args: I) -> Result<Self, ConfigError>
    where
        I: IntoIterator<Item = String>,
    {
        let mut iter = args.into_iter();
        let _program = iter.next();

        let mut host = DEFAULT_HOST.to_string();
        let mut port: Option<u16> = None;
        let mut token_file: Option<PathBuf> = None;
        let mut version = DEFAULT_VERSION.to_string();
        let mut explicit_host_mode: Option<HostMode> = None;
        let mut host_mode_file: Option<PathBuf> = None;
        let mut headless_host = false;
        let mut instance_id: Option<String> = None;
        let mut legacy_upstream: Option<String> = None;
        let mut shadow_log: Option<PathBuf> = None;
        let mut allowed_origins = Vec::new();
        let mut resume_cmd: Option<String> = None;
        let mut lock_home: Option<PathBuf> = None;
        let mut legacy_home: Option<PathBuf> = None;

        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--host" => host = next_value(&mut iter, &arg)?,
                "--port" => {
                    let raw = next_value(&mut iter, &arg)?;
                    let parsed = raw
                        .parse::<u16>()
                        .map_err(|_| ConfigError::InvalidPort(raw))?;
                    port = Some(parsed);
                }
                "--token-file" => token_file = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--version" => version = next_value(&mut iter, &arg)?,
                "--host-mode" => {
                    let raw = next_value(&mut iter, &arg)?;
                    explicit_host_mode = Some(HostMode::from_str(&raw)?);
                }
                "--host-mode-file" => {
                    host_mode_file = Some(PathBuf::from(next_value(&mut iter, &arg)?));
                }
                "--headless-host" => headless_host = true,
                "--instance-id" => instance_id = Some(next_value(&mut iter, &arg)?),
                "--legacy-upstream" => legacy_upstream = Some(next_value(&mut iter, &arg)?),
                "--shadow-log" => shadow_log = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--allowed-origin" => allowed_origins.push(next_value(&mut iter, &arg)?),
                "--resume-cmd" => resume_cmd = Some(next_value(&mut iter, &arg)?),
                "--lock-home" => lock_home = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--legacy-home" => legacy_home = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                other => return Err(ConfigError::UnknownArgument(other.to_string())),
            }
        }

        let port = port.ok_or(ConfigError::MissingRequired("--port"))?;
        let token = resolve_token(token_file.as_deref())?;
        let host_mode = resolve_startup_host_mode(
            headless_host,
            explicit_host_mode,
            host_mode_file.as_deref(),
        )?;
        let env_lock_home = std::env::var(LOCK_HOME_ENV_VAR).ok();
        let env_afdesk_home = std::env::var(AFDESK_HOME_ENV_VAR).ok();
        let env_codeden_home = std::env::var(CODEDEN_HOME_ENV_VAR).ok();
        let env_legacy_home = std::env::var(LEGACY_HOME_ENV_VAR).ok();
        let effective_legacy_home = legacy_home
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                env_legacy_home
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            });
        let user_home = resolve_user_home_dir();
        let lock_home = resolve_lock_home_with_ts_homes(
            lock_home,
            env_lock_home.as_deref(),
            env_afdesk_home.as_deref(),
            env_codeden_home.as_deref(),
            effective_legacy_home.as_deref(),
            user_home.as_deref(),
            legacy_upstream.is_some(),
        )?;

        if legacy_upstream.is_some() && resume_cmd.is_some() {
            return Err(ConfigError::ResumeCmdWithLegacyUpstream);
        }

        Ok(Self {
            host,
            port,
            token,
            version,
            host_mode,
            headless_host,
            instance_id: instance_id.unwrap_or_else(generate_instance_id),
            legacy_upstream,
            shadow_log,
            allowed_origins,
            resume_cmd,
            lock_home,
            legacy_home: effective_legacy_home,
        })
    }
}

pub fn resolve_lock_home(
    cli_lock_home: Option<PathBuf>,
    env_lock_home: Option<&str>,
    env_afdesk_home: Option<&str>,
    env_codeden_home: Option<&str>,
) -> Result<PathBuf, ConfigError> {
    resolve_lock_home_for_mode(
        cli_lock_home,
        env_lock_home,
        env_afdesk_home,
        env_codeden_home,
        false,
    )
}

pub fn resolve_user_home_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    let raw = std::env::var_os("HOME");
    #[cfg(not(unix))]
    let raw = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    raw.filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn split_existing_ancestor(path: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    use std::ffi::OsString;
    use std::path::Component;

    let abs = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    let mut existing = PathBuf::new();
    let mut suffix: Vec<OsString> = Vec::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                if suffix.is_empty() {
                    existing.push(comp.as_os_str());
                } else {
                    suffix.push(comp.as_os_str().to_os_string());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if suffix.is_empty() {
                    let next = existing.join("..");
                    if fs::metadata(&next).is_ok() {
                        existing = next;
                    } else {
                        suffix.push(OsString::from(".."));
                    }
                } else if suffix.last().is_some_and(|last| last != "..") {
                    suffix.pop();
                } else {
                    suffix.push(OsString::from(".."));
                }
            }
            Component::Normal(part) => {
                if suffix.is_empty() {
                    let next = existing.join(part);
                    if fs::metadata(&next).is_ok() {
                        existing = next;
                    } else {
                        suffix.push(part.to_os_string());
                    }
                } else {
                    suffix.push(part.to_os_string());
                }
            }
        }
    }
    (existing, suffix)
}

fn canonicalize_split(anc: PathBuf, suffix: Vec<std::ffi::OsString>) -> PathBuf {
    let mut base = fs::canonicalize(&anc).unwrap_or(anc);
    for part in suffix {
        base.push(part);
    }
    base
}

pub fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
        let (anc_a, suf_a) = split_existing_ancestor(a);
        let (anc_b, suf_b) = split_existing_ancestor(b);
        if suf_a != suf_b {
            return false;
        }
        if let (Ok(ma), Ok(mb)) = (fs::metadata(&anc_a), fs::metadata(&anc_b)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
        canonicalize_split(anc_a, suf_a) == canonicalize_split(anc_b, suf_b)
    }
    #[cfg(not(unix))]
    {
        if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
            return ca == cb;
        }
        let (anc_a, suf_a) = split_existing_ancestor(a);
        let (anc_b, suf_b) = split_existing_ancestor(b);
        canonicalize_split(anc_a, suf_a) == canonicalize_split(anc_b, suf_b)
    }
}

pub fn resolve_lock_home_for_mode(
    cli_lock_home: Option<PathBuf>,
    env_lock_home: Option<&str>,
    env_afdesk_home: Option<&str>,
    env_codeden_home: Option<&str>,
    requires_dedicated: bool,
) -> Result<PathBuf, ConfigError> {
    let user_home = resolve_user_home_dir();
    resolve_lock_home_with_ts_homes(
        cli_lock_home,
        env_lock_home,
        env_afdesk_home,
        env_codeden_home,
        None,
        user_home.as_deref(),
        requires_dedicated,
    )
}

pub fn resolve_lock_home_with_ts_homes(
    cli_lock_home: Option<PathBuf>,
    env_lock_home: Option<&str>,
    env_afdesk_home: Option<&str>,
    env_codeden_home: Option<&str>,
    legacy_home: Option<&Path>,
    user_home: Option<&Path>,
    requires_dedicated: bool,
) -> Result<PathBuf, ConfigError> {
    let resolved = if let Some(dir) = cli_lock_home.filter(|p| !p.as_os_str().is_empty()) {
        dir
    } else if let Some(lock_env) = env_lock_home.filter(|s| !s.is_empty()) {
        PathBuf::from(lock_env)
    } else if requires_dedicated {
        return Err(ConfigError::MissingStranglerLockHome);
    } else {
        for candidate in [env_afdesk_home, env_codeden_home].into_iter().flatten() {
            if !candidate.is_empty() {
                return Ok(PathBuf::from(candidate));
            }
        }
        return Err(ConfigError::MissingLockHome);
    };

    if requires_dedicated {
        for ts_home in [env_afdesk_home, env_codeden_home].into_iter().flatten() {
            if !ts_home.is_empty() && paths_refer_to_same_dir(&resolved, Path::new(ts_home)) {
                return Err(ConfigError::StranglerLockHomeSharesTsHome);
            }
        }
        if let Some(lh) = legacy_home.filter(|p| !p.as_os_str().is_empty())
            && paths_refer_to_same_dir(&resolved, lh)
        {
            return Err(ConfigError::StranglerLockHomeSharesTsHome);
        }
        if let Some(uh) = user_home.filter(|p| !p.as_os_str().is_empty()) {
            for default_dir in [uh.join(".agentflow-desk"), uh.join(".codeden")] {
                if paths_refer_to_same_dir(&resolved, &default_dir) {
                    return Err(ConfigError::StranglerLockHomeSharesTsHome);
                }
            }
        }
    }
    Ok(resolved)
}

fn resolve_token(token_file: Option<&Path>) -> Result<String, ConfigError> {
    let raw = if let Some(path) = token_file {
        read_secure_token_file(path)?
    } else if let Ok(env_tok) = std::env::var(TOKEN_ENV_VAR) {
        env_tok.trim().to_string()
    } else {
        return Err(ConfigError::MissingRequired("--token-file or AFDESK_TOKEN"));
    };

    if raw.chars().count() < MIN_TOKEN_CHARS {
        return Err(ConfigError::TokenTooShort);
    }
    if raw.starts_with("cds_") {
        return Err(ConfigError::ReservedTokenPrefix);
    }
    Ok(raw)
}

fn read_secure_token_file(path: &Path) -> Result<String, ConfigError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path).map_err(|source| ConfigError::TokenFileRead {
        path: path.display().to_string(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| ConfigError::TokenFileRead {
        path: path.display().to_string(),
        source,
    })?;
    if !meta.is_file() {
        return Err(ConfigError::TokenFileNotRegular(path.display().to_string()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o777) != 0o600 {
            return Err(ConfigError::TokenFilePermissions(
                path.display().to_string(),
            ));
        }
    }
    let mut contents = String::new();
    file.read_to_string(&mut contents)
        .map_err(|source| ConfigError::TokenFileRead {
            path: path.display().to_string(),
            source,
        })?;
    Ok(contents.trim().to_string())
}

pub fn resolve_host_mode_file_path(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit
        && !path.as_os_str().is_empty()
    {
        return path.to_path_buf();
    }
    if let Ok(env_val) = std::env::var(HOST_MODE_FILE_ENV_VAR) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    PathBuf::from(DEFAULT_HOST_MODE_FILE)
}

pub fn resolve_startup_host_mode(
    headless_host: bool,
    explicit_mode: Option<HostMode>,
    mode_file: Option<&Path>,
) -> Result<HostMode, ConfigError> {
    if !headless_host {
        if let Some(mode) = explicit_mode
            && mode != HostMode::Normal
        {
            return Err(match mode {
                HostMode::BootHold => ConfigError::BootHoldRequiresHeadless,
                HostMode::Quarantine | HostMode::Adopting => {
                    ConfigError::RefusedHostMode(mode.as_str().to_string())
                }
                HostMode::Normal => unreachable!(),
            });
        }
        return Ok(HostMode::Normal);
    }

    let resolved_path = resolve_host_mode_file_path(mode_file);
    let contents = fs::read_to_string(&resolved_path).map_err(|source| ConfigError::ModeFileRead {
        path: resolved_path.display().to_string(),
        source,
    })?;
    let file_mode = HostMode::from_str(contents.trim())?;

    if let Some(explicit) = explicit_mode {
        if matches!(explicit, HostMode::Quarantine | HostMode::Adopting) {
            return Err(ConfigError::RefusedHostMode(explicit.as_str().to_string()));
        }
        if explicit != file_mode {
            return Err(ConfigError::HostModeConflict {
                explicit: explicit.as_str().to_string(),
                file_mode: file_mode.as_str().to_string(),
            });
        }
    }

    match file_mode {
        HostMode::Normal | HostMode::BootHold => Ok(file_mode),
        HostMode::Quarantine | HostMode::Adopting => {
            Err(ConfigError::RefusedHostMode(file_mode.as_str().to_string()))
        }
    }
}

fn next_value<I>(iter: &mut I, flag: &str) -> Result<String, ConfigError>
where
    I: Iterator<Item = String>,
{
    iter.next()
        .ok_or_else(|| ConfigError::MissingValue(flag.to_string()))
}

pub fn generate_instance_id() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = fs::File::open("/dev/urandom")
        && file.read_exact(&mut bytes).is_ok()
    {
        return encode_hex(&bytes);
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = INSTANCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("{:016x}{:08x}{:08x}", nanos as u64, pid, seq)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
