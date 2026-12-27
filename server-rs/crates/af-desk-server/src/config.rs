use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use af_protocol::host_mode::HostMode;
use thiserror::Error;

pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_ATTACH_PORT: u16 = 4327;
pub const DEFAULT_VERSION: &str = "0.7.14";
pub const TOKEN_ENV_VAR: &str = "AFDESK_TOKEN";
pub const ATTACH_PORT_ENV_VAR: &str = "AFDESK_ATTACH_PORT";
pub const SSH_ATTACH_PORT_ENV_VAR: &str = "AFDESK_SSH_ATTACH_PORT";
pub const DEFAULT_HOST_MODE_FILE: &str = "/run/afdesk/mode";
pub const HOST_MODE_FILE_ENV_VAR: &str = "AFDESK_HOST_MODE_FILE";
pub const HEADLESS_HOST_ENV_VAR: &str = "AFDESK_HEADLESS_HOST";
pub const ENABLE_SSH_ATTACH_ENV_VAR: &str = "AFDESK_ENABLE_SSH_ATTACH";
pub const LOCK_HOME_ENV_VAR: &str = "AFDESK_LOCK_HOME";
pub const AFDESK_HOME_ENV_VAR: &str = "AFDESK_HOME";
pub const CODEDEN_HOME_ENV_VAR: &str = "CODEDEN_HOME";
pub const LEGACY_HOME_ENV_VAR: &str = "AFDESK_LEGACY_HOME";
pub const DATA_DIR_ENV_VAR: &str = "AFDESK_DATA_DIR";
pub const WEB_DIR_ENV_VAR: &str = "AFDESK_WEB_DIR";
pub const MIGRATIONS_DIR_ENV_VAR: &str = "AFDESK_MIGRATIONS_DIR";
pub use crate::publish_credential::{AFDESK_DATA_VOLUME_ROOT_ENV, CODEDEN_GIT_CREDENTIAL_FILE_ENV};
pub const MIN_TOKEN_CHARS: usize = 32;

static INSTANCE_SEQ: AtomicU64 = AtomicU64::new(1);

impl From<af_protocol::ParseHostModeError> for ConfigError {
    fn from(err: af_protocol::ParseHostModeError) -> Self {
        Self::InvalidHostMode(err.0)
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub attach_port: Option<u16>,
    pub token: String,
    pub version: String,
    pub host_mode: HostMode,
    pub headless_host: bool,
    pub enable_ssh_attach: bool,
    pub instance_id: String,
    pub legacy_upstream: Option<String>,
    pub shadow_log: Option<PathBuf>,
    pub allowed_origins: Vec<String>,
    pub resume_cmd: Option<String>,
    pub lock_home: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub web_dir: Option<PathBuf>,
    pub migrations_dir: Option<PathBuf>,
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
    HostModeConflict { explicit: String, file_mode: String },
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
    #[error(
        "missing required lock home: pass --lock-home or set AFDESK_LOCK_HOME / AFDESK_HOME / CODEDEN_HOME"
    )]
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
        let mut cli_attach_port: Option<u16> = None;
        let mut token_file: Option<PathBuf> = None;
        let mut version = DEFAULT_VERSION.to_string();
        let mut explicit_host_mode: Option<HostMode> = None;
        let mut host_mode_file: Option<PathBuf> = None;
        let mut headless_host = false;
        let mut enable_ssh_attach = false;
        let mut instance_id: Option<String> = None;
        let mut legacy_upstream: Option<String> = None;
        let mut shadow_log: Option<PathBuf> = None;
        let mut allowed_origins = Vec::new();
        let mut resume_cmd: Option<String> = None;
        let mut home: Option<PathBuf> = None;
        let mut lock_home: Option<PathBuf> = None;
        let mut legacy_home: Option<PathBuf> = None;
        let mut data_dir: Option<PathBuf> = None;
        let mut web_dir: Option<PathBuf> = None;
        let mut migrations_dir: Option<PathBuf> = None;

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
                "--attach-port" => {
                    let raw = next_value(&mut iter, &arg)?;
                    let parsed = raw
                        .parse::<u16>()
                        .map_err(|_| ConfigError::InvalidPort(raw))?;
                    cli_attach_port = Some(parsed);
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
                "--enable-ssh-attach" => enable_ssh_attach = true,
                "--instance-id" => instance_id = Some(next_value(&mut iter, &arg)?),
                "--legacy-upstream" => legacy_upstream = Some(next_value(&mut iter, &arg)?),
                "--shadow-log" => shadow_log = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--allowed-origin" => allowed_origins.push(next_value(&mut iter, &arg)?),
                "--resume-cmd" => resume_cmd = Some(next_value(&mut iter, &arg)?),
                "--home" => {
                    let raw = next_value(&mut iter, &arg)?;
                    if raw.trim().is_empty() {
                        return Err(ConfigError::MissingValue(arg));
                    }
                    home = Some(PathBuf::from(raw));
                }
                "--lock-home" => lock_home = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--legacy-home" => legacy_home = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--data-dir" => data_dir = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--web-dir" => web_dir = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--migrations-dir" => {
                    migrations_dir = Some(PathBuf::from(next_value(&mut iter, &arg)?));
                }
                other => return Err(ConfigError::UnknownArgument(other.to_string())),
            }
        }

        let headless_host = headless_host
            || std::env::var(HEADLESS_HOST_ENV_VAR)
                .ok()
                .and_then(|v| parse_env_bool_flag(&v))
                .unwrap_or(false);
        let enable_ssh_attach = enable_ssh_attach
            || std::env::var(ENABLE_SSH_ATTACH_ENV_VAR)
                .ok()
                .and_then(|v| parse_env_bool_flag(&v))
                .unwrap_or(false);
        let port = port.ok_or(ConfigError::MissingRequired("--port"))?;
        let env_attach_port = std::env::var(ATTACH_PORT_ENV_VAR)
            .ok()
            .filter(|v| !trim_ecma_whitespace(v).is_empty())
            .or_else(|| {
                std::env::var(SSH_ATTACH_PORT_ENV_VAR)
                    .ok()
                    .filter(|v| !trim_ecma_whitespace(v).is_empty())
            });
        let attach_port = Some(resolve_attach_port(
            cli_attach_port,
            env_attach_port.as_deref(),
            port,
        )?);
        let token = resolve_token(token_file.as_deref(), home.as_deref())?;
        let host_mode = resolve_startup_host_mode(
            headless_host,
            explicit_host_mode,
            host_mode_file.as_deref(),
        )?;
        let env_lock_home = std::env::var(LOCK_HOME_ENV_VAR).ok();
        let env_afdesk_home = std::env::var(AFDESK_HOME_ENV_VAR).ok();
        let env_codeden_home = std::env::var(CODEDEN_HOME_ENV_VAR).ok();
        let env_legacy_home = std::env::var(LEGACY_HOME_ENV_VAR).ok();
        let mut legacy_homes = Vec::new();
        if let Some(cli_lh) = legacy_home.filter(|p| !p.as_os_str().is_empty()) {
            legacy_homes.push(cli_lh);
        }
        if let Some(env_lh) = env_legacy_home.filter(|s| !s.is_empty()) {
            let env_path = PathBuf::from(env_lh);
            if !legacy_homes.contains(&env_path) {
                legacy_homes.push(env_path);
            }
        }
        let user_home_res = resolve_user_home_resolution();
        let effective_lock_home = lock_home
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| home.clone());
        let lock_home = resolve_lock_home_with_home_resolution(
            effective_lock_home,
            env_lock_home.as_deref(),
            env_afdesk_home.as_deref(),
            env_codeden_home.as_deref(),
            &legacy_homes,
            &user_home_res,
            legacy_upstream.is_some(),
        )?;

        if legacy_upstream.is_some() && resume_cmd.is_some() {
            return Err(ConfigError::ResumeCmdWithLegacyUpstream);
        }

        let resolved_data_dir = data_dir
            .filter(|p| !p.as_os_str().is_empty())
            .or(home)
            .or_else(|| resolve_optional_path(None, DATA_DIR_ENV_VAR));
        let resolved_web_dir = resolve_optional_path(web_dir, WEB_DIR_ENV_VAR);
        let resolved_migrations_dir = resolve_optional_path(migrations_dir, MIGRATIONS_DIR_ENV_VAR);

        Ok(Self {
            host,
            port,
            attach_port,
            token,
            version,
            host_mode,
            headless_host,
            enable_ssh_attach,
            instance_id: instance_id.unwrap_or_else(generate_instance_id),
            legacy_upstream,
            shadow_log,
            allowed_origins,
            resume_cmd,
            lock_home,
            data_dir: resolved_data_dir,
            web_dir: resolved_web_dir,
            migrations_dir: resolved_migrations_dir,
        })
    }

    pub fn effective_attach_port(&self) -> u16 {
        resolve_attach_port(self.attach_port, None, self.port).unwrap_or(DEFAULT_ATTACH_PORT)
    }

    pub fn ssh_attach_enabled(&self) -> bool {
        (self.headless_host || self.enable_ssh_attach)
            && matches!(self.host_mode, HostMode::Normal | HostMode::BootHold)
            && self.legacy_upstream.is_none()
    }
}

pub fn resolve_attach_port(
    cli_port: Option<u16>,
    env_val: Option<&str>,
    main_port: u16,
) -> Result<u16, ConfigError> {
    if let Some(p) = cli_port {
        return Ok(p);
    }
    if let Some(raw) = env_val.map(trim_ecma_whitespace).filter(|s| !s.is_empty()) {
        return raw
            .parse::<u16>()
            .map_err(|_| ConfigError::InvalidPort(raw.to_string()));
    }
    Ok(if main_port == 0 {
        0
    } else {
        DEFAULT_ATTACH_PORT
    })
}

fn resolve_optional_path(cli: Option<PathBuf>, env_var: &str) -> Option<PathBuf> {
    if let Some(p) = cli
        && !p.as_os_str().is_empty()
    {
        return Some(p);
    }
    std::env::var(env_var)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

#[cfg(any(test, feature = "test-support"))]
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

const MAX_SYMLINK_HOPS: usize = 40;

pub fn parse_passwd_home_for_uid(passwd: &str, uid: u32) -> Option<PathBuf> {
    for line in passwd.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.split(':');
        let (Some(_), Some(_), Some(uid_str), Some(_), Some(_), Some(home), Some(_shell), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if uid_str.parse::<u32>().ok() == Some(uid) && !home.is_empty() {
            return Some(PathBuf::from(home));
        }
    }
    None
}

pub fn parse_dscl_nfs_home(stdout: &str) -> Option<PathBuf> {
    let mut lines = stdout.lines();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("NFSHomeDirectory:") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
            if let Some(next_line) = lines.next() {
                let next_trimmed = next_line.trim();
                if !next_trimmed.is_empty() {
                    return Some(PathBuf::from(next_trimmed));
                }
            }
        }
    }
    None
}

#[cfg(unix)]
fn run_command_stdout(bins: &[&str], args: &[&str]) -> Option<String> {
    for bin in bins {
        let mut cmd = Command::new(bin);
        crate::publish_credential::strip_publish_credential_std_env(&mut cmd);
        match cmd
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
        {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        }
    }
    None
}

#[cfg(unix)]
fn current_unix_uid() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata("/proc/self") {
            return Some(meta.uid());
        }
    }
    run_command_stdout(&["/usr/bin/id", "id"], &["-u"])?
        .parse::<u32>()
        .ok()
}

pub fn resolve_os_home_without_env() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        if let Some(uid) = current_unix_uid() {
            let uid_arg = uid.to_string();
            if let Some(getent_line) = run_command_stdout(
                &["/usr/bin/getent", "/bin/getent", "getent"],
                &["passwd", &uid_arg],
            ) && let Some(home) = parse_passwd_home_for_uid(&getent_line, uid)
            {
                return Some(home);
            }
            if let Ok(passwd) = fs::read_to_string("/etc/passwd")
                && let Some(home) = parse_passwd_home_for_uid(&passwd, uid)
            {
                return Some(home);
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(user) = run_command_stdout(&["/usr/bin/id", "id"], &["-un"]) {
                let target = format!("/Users/{user}");
                for node in ["/Search", "."] {
                    if let Some(out) = run_command_stdout(
                        &["/usr/bin/dscl"],
                        &[node, "-read", &target, "NFSHomeDirectory"],
                    ) && let Some(home) = parse_dscl_nfs_home(&out)
                    {
                        return Some(home);
                    }
                }
            }
        }
        None
    }
    #[cfg(not(unix))]
    {
        None
    }
}

pub struct UserHomeResolution {
    pub dirs: Vec<PathBuf>,
    pub account_home_resolved: bool,
}

pub fn resolve_user_home_resolution() -> UserHomeResolution {
    #[cfg(unix)]
    {
        match std::env::var_os("HOME") {
            Some(v) if !v.is_empty() => UserHomeResolution {
                dirs: vec![PathBuf::from(v)],
                account_home_resolved: true,
            },
            Some(_) => {
                let mut dirs = Vec::new();
                if let Ok(cwd) = std::env::current_dir() {
                    dirs.push(cwd);
                }
                let os_home = resolve_os_home_without_env();
                let account_home_resolved = os_home.is_some();
                if let Some(os_home) = os_home
                    && !dirs.contains(&os_home)
                {
                    dirs.push(os_home);
                }
                UserHomeResolution {
                    dirs,
                    account_home_resolved,
                }
            }
            None => {
                let dirs: Vec<PathBuf> = resolve_os_home_without_env().into_iter().collect();
                let account_home_resolved = !dirs.is_empty();
                UserHomeResolution {
                    dirs,
                    account_home_resolved,
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let mut out = Vec::new();
        let mut include_cwd = false;
        match std::env::var_os("USERPROFILE") {
            Some(v) if !v.is_empty() => out.push(PathBuf::from(v)),
            Some(_) => include_cwd = true,
            None => {}
        }
        if out.is_empty() {
            if let (Some(drive), Some(path)) = (
                std::env::var_os("HOMEDRIVE").filter(|s| !s.is_empty()),
                std::env::var_os("HOMEPATH").filter(|s| !s.is_empty()),
            ) {
                let mut combined = PathBuf::from(drive);
                combined.push(path);
                out.push(combined);
            }
            match std::env::var_os("HOME") {
                Some(v) if !v.is_empty() => {
                    let p = PathBuf::from(v);
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
                Some(_) => include_cwd = true,
                None => {}
            }
        }
        let mut account_home_resolved = !out.is_empty();
        if include_cwd
            && let Ok(cwd) = std::env::current_dir()
            && !out.contains(&cwd)
        {
            out.push(cwd);
        }
        if let Some(os_home) = resolve_os_home_without_env() {
            account_home_resolved = true;
            if !out.contains(&os_home) {
                out.push(os_home);
            }
        }
        UserHomeResolution {
            dirs: out,
            account_home_resolved,
        }
    }
}

fn normalize_lexical(path: &Path) -> PathBuf {
    use std::path::Component;

    let abs = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(stack.last(), Some(Component::Normal(_))) {
                    stack.pop();
                } else if !matches!(
                    stack.last(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    stack.push(comp);
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                stack.push(comp);
            }
        }
    }
    if stack.is_empty() {
        return PathBuf::from(".");
    }
    let mut out = PathBuf::new();
    for comp in stack {
        out.push(comp.as_os_str());
    }
    out
}

pub fn suffixes_equal_with_case_fold(
    a: &[std::ffi::OsString],
    b: &[std::ffi::OsString],
    case_insensitive: bool,
) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if !case_insensitive {
        return a == b;
    }
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase())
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

enum QueueComp {
    PrefixRoot(std::ffi::OsString),
    Parent,
    Normal(std::ffi::OsString),
}

fn components_to_queue(path: &Path) -> Vec<QueueComp> {
    use std::path::Component;

    let mut out = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                out.push(QueueComp::PrefixRoot(comp.as_os_str().to_os_string()));
            }
            Component::CurDir => {}
            Component::ParentDir => out.push(QueueComp::Parent),
            Component::Normal(part) => out.push(QueueComp::Normal(part.to_os_string())),
        }
    }
    out
}

fn expand_path_symlinks(path: &Path) -> PathBuf {
    use std::collections::VecDeque;

    let abs = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    let mut queue: VecDeque<QueueComp> = components_to_queue(&abs).into();
    let mut resolved = PathBuf::new();
    let mut hops = 0usize;

    while let Some(comp) = queue.pop_front() {
        match comp {
            QueueComp::PrefixRoot(r) => resolved.push(r),
            QueueComp::Parent => {
                if resolved.file_name().is_some() {
                    resolved.pop();
                }
            }
            QueueComp::Normal(part) => {
                let candidate = resolved.join(&part);
                if hops < MAX_SYMLINK_HOPS
                    && let Ok(meta) = fs::symlink_metadata(&candidate)
                    && meta.file_type().is_symlink()
                    && let Ok(target) = fs::read_link(&candidate)
                {
                    hops += 1;
                    let target_comps = components_to_queue(&target);
                    if target.is_absolute()
                        || matches!(target_comps.first(), Some(QueueComp::PrefixRoot(_)))
                    {
                        resolved.clear();
                    }
                    for c in target_comps.into_iter().rev() {
                        queue.push_front(c);
                    }
                    continue;
                }
                resolved = candidate;
            }
        }
    }
    resolved
}

fn same_dir_resolved(a: &Path, b: &Path) -> bool {
    let exp_a = expand_path_symlinks(a);
    let exp_b = expand_path_symlinks(b);
    let case_insensitive = cfg!(any(target_os = "macos", windows));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if let (Ok(ma), Ok(mb)) = (fs::metadata(&exp_a), fs::metadata(&exp_b)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
        let (anc_a, suf_a) = split_existing_ancestor(&exp_a);
        let (anc_b, suf_b) = split_existing_ancestor(&exp_b);
        if !suffixes_equal_with_case_fold(&suf_a, &suf_b, case_insensitive) {
            return false;
        }
        if let (Ok(ma), Ok(mb)) = (fs::metadata(&anc_a), fs::metadata(&anc_b)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
        let base_a = fs::canonicalize(&anc_a).unwrap_or(anc_a);
        let base_b = fs::canonicalize(&anc_b).unwrap_or(anc_b);
        base_a == base_b
    }
    #[cfg(not(unix))]
    {
        if let (Ok(ca), Ok(cb)) = (fs::canonicalize(&exp_a), fs::canonicalize(&exp_b)) {
            return ca == cb;
        }
        let (anc_a, suf_a) = split_existing_ancestor(&exp_a);
        let (anc_b, suf_b) = split_existing_ancestor(&exp_b);
        if !suffixes_equal_with_case_fold(&suf_a, &suf_b, case_insensitive) {
            return false;
        }
        let base_a = fs::canonicalize(&anc_a).unwrap_or(anc_a);
        let base_b = fs::canonicalize(&anc_b).unwrap_or(anc_b);
        base_a == base_b
    }
}

pub fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return false;
    }
    let lex_a = normalize_lexical(a);
    let lex_b = normalize_lexical(b);
    same_dir_resolved(a, b)
        || same_dir_resolved(&lex_a, &lex_b)
        || same_dir_resolved(a, &lex_b)
        || same_dir_resolved(&lex_a, b)
}

fn lock_home_ends_with_default_ts_dir(path: &Path) -> bool {
    let case_insensitive = cfg!(any(target_os = "macos", windows));
    let candidates = [
        normalize_lexical(path),
        normalize_lexical(&expand_path_symlinks(path)),
    ];
    for cand in candidates {
        if let Some(name) = cand.file_name() {
            let raw = name.to_string_lossy();
            let norm = if case_insensitive {
                raw.to_lowercase()
            } else {
                raw.into_owned()
            };
            if norm == ".agentflow-desk" || norm == ".codeden" {
                return true;
            }
        }
    }
    false
}

#[cfg(any(test, feature = "test-support"))]
pub fn resolve_lock_home_for_mode(
    cli_lock_home: Option<PathBuf>,
    env_lock_home: Option<&str>,
    env_afdesk_home: Option<&str>,
    env_codeden_home: Option<&str>,
    requires_dedicated: bool,
) -> Result<PathBuf, ConfigError> {
    let res = resolve_user_home_resolution();
    resolve_lock_home_with_home_resolution(
        cli_lock_home,
        env_lock_home,
        env_afdesk_home,
        env_codeden_home,
        &[],
        &res,
        requires_dedicated,
    )
}

pub fn resolve_lock_home_with_home_resolution(
    cli_lock_home: Option<PathBuf>,
    env_lock_home: Option<&str>,
    env_afdesk_home: Option<&str>,
    env_codeden_home: Option<&str>,
    legacy_homes: &[PathBuf],
    home_res: &UserHomeResolution,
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
        for lh in legacy_homes.iter().filter(|p| !p.as_os_str().is_empty()) {
            if paths_refer_to_same_dir(&resolved, lh) {
                return Err(ConfigError::StranglerLockHomeSharesTsHome);
            }
        }
        let non_empty_homes: Vec<&PathBuf> = home_res
            .dirs
            .iter()
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        for uh in &non_empty_homes {
            for default_dir in [uh.join(".agentflow-desk"), uh.join(".codeden")] {
                if paths_refer_to_same_dir(&resolved, &default_dir) {
                    return Err(ConfigError::StranglerLockHomeSharesTsHome);
                }
            }
        }
        if (non_empty_homes.is_empty() || !home_res.account_home_resolved)
            && lock_home_ends_with_default_ts_dir(&resolved)
        {
            return Err(ConfigError::StranglerLockHomeSharesTsHome);
        }
    }
    Ok(resolved)
}

fn resolve_token(token_file: Option<&Path>, home: Option<&Path>) -> Result<String, ConfigError> {
    let raw = if let Some(path) = token_file {
        read_secure_token_file(path)?
    } else if let Ok(env_tok) = std::env::var(TOKEN_ENV_VAR) {
        trim_ecma_whitespace(&env_tok).to_string()
    } else if let Some(home_dir) = home {
        ensure_install_token_file(home_dir)?
    } else {
        return Err(ConfigError::MissingRequired("--token-file or AFDESK_TOKEN"));
    };

    if raw.encode_utf16().count() < MIN_TOKEN_CHARS {
        return Err(ConfigError::TokenTooShort);
    }
    if raw.starts_with("cds_") {
        return Err(ConfigError::ReservedTokenPrefix);
    }
    Ok(raw)
}

fn ensure_install_token_file(home_dir: &Path) -> Result<String, ConfigError> {
    #[cfg(unix)]
    if let Ok(meta) = fs::symlink_metadata(home_dir)
        && (meta.file_type().is_symlink() || !meta.is_dir())
    {
        return Err(ConfigError::TokenFileNotRegular(
            home_dir.display().to_string(),
        ));
    }
    fs::create_dir_all(home_dir).map_err(|source| ConfigError::TokenFileRead {
        path: home_dir.display().to_string(),
        source,
    })?;
    let token_path = home_dir.join("install-token");
    match read_secure_token_file(&token_path) {
        Ok(tok) => return Ok(tok),
        Err(ConfigError::TokenFileRead { ref source, .. })
            if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW);
    }
    match options.open(&token_path) {
        Ok(mut file) => {
            if let Err(source) = file
                .write_all(token.as_bytes())
                .and_then(|()| file.sync_all())
            {
                let _ = fs::remove_file(&token_path);
                return Err(ConfigError::TokenFileRead {
                    path: token_path.display().to_string(),
                    source,
                });
            }
            Ok(token)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            read_secure_token_file(&token_path)
        }
        Err(source) => Err(ConfigError::TokenFileRead {
            path: token_path.display().to_string(),
            source,
        }),
    }
}

fn read_secure_token_file(path: &Path) -> Result<String, ConfigError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(path)
        .map_err(|source| ConfigError::TokenFileRead {
            path: path.display().to_string(),
            source,
        })?;
    let meta = file
        .metadata()
        .map_err(|source| ConfigError::TokenFileRead {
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
    Ok(trim_ecma_whitespace(&contents).to_string())
}

fn is_ecma_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{0085}')
}

pub fn trim_ecma_whitespace(s: &str) -> &str {
    s.trim_matches(is_ecma_whitespace)
}

pub fn parse_env_bool_flag(raw: &str) -> Option<bool> {
    let trimmed = trim_ecma_whitespace(raw);
    if trimmed.eq_ignore_ascii_case("1") || trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("0") || trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub fn resolve_host_mode_file_path(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        if let Some(raw) = path.to_str() {
            let trimmed = trim_ecma_whitespace(raw);
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        } else if !path.as_os_str().is_empty() {
            return path.to_path_buf();
        }
    }
    if let Ok(env_val) = std::env::var(HOST_MODE_FILE_ENV_VAR) {
        let trimmed = trim_ecma_whitespace(&env_val);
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
    let contents =
        fs::read_to_string(&resolved_path).map_err(|source| ConfigError::ModeFileRead {
            path: resolved_path.display().to_string(),
            source,
        })?;
    let file_mode = HostMode::from_str(trim_ecma_whitespace(&contents))?;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_token_file(dir: &Path) -> PathBuf {
        let path = dir.join("install.token");
        fs::write(&path, "test-config-token-0123456789abcdef0123456789abcdef")
            .expect("write token");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
        }
        path
    }

    #[test]
    fn enable_ssh_attach_decouples_from_headless_host_and_mode_file() {
        let root = std::env::temp_dir().join(format!(
            "af-config-ssh-attach-{}-{}",
            std::process::id(),
            generate_instance_id()
        ));
        let lock_dir = root.join("lock");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let token_file = write_test_token_file(&root);
        let missing_mode_file = root.join("does-not-exist.mode");

        let cfg = Config::from_args(vec![
            "af-desk-server".to_string(),
            "--port".to_string(),
            "0".to_string(),
            "--token-file".to_string(),
            token_file.display().to_string(),
            "--lock-home".to_string(),
            lock_dir.display().to_string(),
            "--host-mode-file".to_string(),
            missing_mode_file.display().to_string(),
            "--enable-ssh-attach".to_string(),
        ])
        .expect("non-headless enable-ssh-attach must skip host mode file");
        assert!(!cfg.headless_host);
        assert!(cfg.enable_ssh_attach);
        assert_eq!(cfg.host_mode, HostMode::Normal);
        assert!(cfg.ssh_attach_enabled());

        let mut legacy_cfg = cfg.clone();
        legacy_cfg.legacy_upstream = Some("http://127.0.0.1:4399".to_string());
        assert!(!legacy_cfg.ssh_attach_enabled());

        let mut quarantine_cfg = cfg.clone();
        quarantine_cfg.host_mode = HostMode::Quarantine;
        assert!(!quarantine_cfg.ssh_attach_enabled());

        let mut adopting_cfg = cfg.clone();
        adopting_cfg.host_mode = HostMode::Adopting;
        assert!(!adopting_cfg.ssh_attach_enabled());

        let mut default_cfg = cfg.clone();
        default_cfg.enable_ssh_attach = false;
        assert!(!default_cfg.ssh_attach_enabled());

        let boot_hold_err = Config::from_args(vec![
            "af-desk-server".to_string(),
            "--port".to_string(),
            "0".to_string(),
            "--token-file".to_string(),
            token_file.display().to_string(),
            "--lock-home".to_string(),
            lock_dir.display().to_string(),
            "--host-mode".to_string(),
            "boot-hold".to_string(),
            "--enable-ssh-attach".to_string(),
        ])
        .expect_err("boot-hold must still require --headless-host");
        assert!(matches!(
            boot_hold_err,
            ConfigError::BootHoldRequiresHeadless
        ));

        let headless_err = Config::from_args(vec![
            "af-desk-server".to_string(),
            "--port".to_string(),
            "0".to_string(),
            "--token-file".to_string(),
            token_file.display().to_string(),
            "--lock-home".to_string(),
            lock_dir.display().to_string(),
            "--host-mode-file".to_string(),
            missing_mode_file.display().to_string(),
            "--headless-host".to_string(),
        ])
        .expect_err("headless-host must still require host mode file");
        assert!(matches!(headless_err, ConfigError::ModeFileRead { .. }));

        let mode_file = root.join("host.mode");
        fs::write(&mode_file, "boot-hold\n").expect("write mode file");
        let headless_cfg = Config::from_args(vec![
            "af-desk-server".to_string(),
            "--port".to_string(),
            "0".to_string(),
            "--token-file".to_string(),
            token_file.display().to_string(),
            "--lock-home".to_string(),
            lock_dir.display().to_string(),
            "--host-mode-file".to_string(),
            mode_file.display().to_string(),
            "--headless-host".to_string(),
        ])
        .expect("headless-host with mode file");
        assert!(headless_cfg.headless_host);
        assert!(!headless_cfg.enable_ssh_attach);
        assert_eq!(headless_cfg.host_mode, HostMode::BootHold);
        assert!(headless_cfg.ssh_attach_enabled());

        let _ = fs::remove_dir_all(&root);
    }
}
