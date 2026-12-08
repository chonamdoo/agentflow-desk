use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use uuid::Uuid;

pub const AGY_PM_SANDBOX_OPT_IN_ENV: &str = "AFDESK_AGY_PM_SANDBOX";

pub const AGY_PM_SANDBOX_UNAVAILABLE_CODE: &str = "agy_pm_sandbox_unavailable";

pub const MACOS_SANDBOX_EXEC_BIN: &str = "/usr/bin/sandbox-exec";

pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs, its export in server-rs/crates/af-desk-server/src/providers/mod.rs, its spawn wrapping in server-rs/crates/af-desk-server/src/agy_acp.rs, its probe in server-rs/crates/af-desk-server/src/capability/misc.rs, and server-rs/crates/af-desk-server/tests/agy_pm_sandbox_e2e.rs when upstream agy CLI ships a native read-only permission lock that enforces filesystem and network isolation without an OS Seatbelt wrapper.";

const MACOS_SYSTEM_ROOT_SYMLINKS: &[&str] = &["/tmp", "/var", "/etc"];

const ALLOWED_MACH_LOOKUP_SERVICES: &[&str] = &[
    "com.apple.SystemConfiguration.configd",
    "com.apple.SystemConfiguration.DNSConfiguration",
    "com.apple.SecurityServer",
    "com.apple.securityd.xpc",
    "com.apple.trustd",
    "com.apple.trustd.agent",
    "com.apple.TrustEvaluationAgent",
    "com.apple.logd",
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.notification_center",
    "com.apple.cfprefsd.daemon",
    "com.apple.cfprefsd.agent",
    "com.apple.dnssd.service",
    "com.apple.nsurlsessiond",
];

const DISALLOWED_LEADER_TMP_ROOTS: &[&str] = &[
    "/tmp",
    "/private",
    "/private/tmp",
    "/var",
    "/private/var",
    "/var/tmp",
    "/private/var/tmp",
    "/var/folders",
    "/private/var/folders",
    "/users",
    "/home",
    "/etc",
    "/private/etc",
    "/system",
    "/library",
    "/dev",
    "/root",
    "/var/root",
    "/private/var/root",
    "/proc",
    "/sys",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyPmSandboxUnsupportedReason {
    OptInDisabled,
    ClassBDisabled,
    UnsupportedPlatform,
    SandboxExecMissing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyPmSandboxSupport {
    Supported,
    Unsupported(AgyPmSandboxUnsupportedReason),
}

impl AgyPmSandboxSupport {
    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }

    pub const fn unsupported_reason(self) -> Option<AgyPmSandboxUnsupportedReason> {
        match self {
            Self::Supported => None,
            Self::Unsupported(reason) => Some(reason),
        }
    }

    pub const fn diagnostic_message(self) -> &'static str {
        match self {
            Self::Supported => "AGY PM OS sandbox is supported on this host.",
            Self::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled) => {
                "AGY PM OS sandbox requires explicit opt-in (AFDESK_AGY_PM_SANDBOX=1)."
            }
            Self::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled) => {
                "AGY PM OS sandbox is disabled because Class B workarounds are turned off (AFDESK_B_OFF=1 or AF_B_OFF=1)."
            }
            Self::Unsupported(AgyPmSandboxUnsupportedReason::UnsupportedPlatform) => {
                "AGY PM OS sandbox requires macOS Seatbelt (/usr/bin/sandbox-exec) and is not supported on this platform."
            }
            Self::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing) => {
                "AGY PM OS sandbox requires an executable /usr/bin/sandbox-exec binary on this host."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgyPmNetworkPolicy {
    StrictLoopbackOnly { allowed_loopback_ports: Vec<u16> },
    AgyModelApiAndLoopback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyPmSandboxConfig {
    pub leader_tmp_dir: PathBuf,
    pub workspace_root: Option<PathBuf>,
    pub denied_read_paths: Vec<PathBuf>,
    pub allowed_read_subpaths: Vec<PathBuf>,
    pub network_policy: AgyPmNetworkPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgyPmSandboxError {
    #[error("{message}")]
    Unavailable {
        reason: AgyPmSandboxUnsupportedReason,
        message: String,
    },
    #[error("Invalid AGY PM sandbox path for {field}: {detail}")]
    InvalidPath { field: &'static str, detail: String },
    #[error("Nested sandbox-exec wrapping is forbidden for AGY PM sandbox")]
    NestedSandboxRejected,
    #[error("AGY PM sandbox {context} failed: {detail}")]
    Io {
        context: &'static str,
        detail: String,
    },
}

impl AgyPmSandboxError {
    pub const fn code(&self) -> &'static str {
        AGY_PM_SANDBOX_UNAVAILABLE_CODE
    }
}

fn is_workaround_disabled_values(afdesk_b_off: Option<&str>, af_b_off: Option<&str>) -> bool {
    crate::mcp_schema_compat::is_class_b_off_value(afdesk_b_off)
        || crate::mcp_schema_compat::is_class_b_off_value(af_b_off)
}

pub fn is_agy_pm_sandbox_opted_in_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|val| val.trim() == "1")
}

pub fn is_agy_pm_sandbox_opted_in() -> bool {
    is_agy_pm_sandbox_opted_in_value(std::env::var(AGY_PM_SANDBOX_OPT_IN_ENV).ok().as_deref())
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn probe_agy_pm_sandbox_support_with(
    is_macos: bool,
    sandbox_exec_path: &Path,
    afdesk_b_off: Option<&str>,
    af_b_off: Option<&str>,
) -> AgyPmSandboxSupport {
    if is_workaround_disabled_values(afdesk_b_off, af_b_off) {
        return AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled);
    }
    if !is_macos {
        return AgyPmSandboxSupport::Unsupported(
            AgyPmSandboxUnsupportedReason::UnsupportedPlatform,
        );
    }
    if !is_executable_file(sandbox_exec_path) {
        return AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing);
    }
    AgyPmSandboxSupport::Supported
}

pub fn probe_agy_pm_sandbox_support() -> AgyPmSandboxSupport {
    probe_agy_pm_sandbox_support_with(
        cfg!(target_os = "macos"),
        Path::new(MACOS_SANDBOX_EXEC_BIN),
        std::env::var(crate::mcp_schema_compat::CLASS_B_OFF_ENV)
            .ok()
            .as_deref(),
        std::env::var("AF_B_OFF").ok().as_deref(),
    )
}

pub fn agy_pm_sandbox_effective_support_with(
    opt_in_env: Option<&str>,
    host_support: AgyPmSandboxSupport,
) -> AgyPmSandboxSupport {
    if !is_agy_pm_sandbox_opted_in_value(opt_in_env) {
        return AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled);
    }
    host_support
}

pub fn agy_pm_sandbox_effective_support() -> AgyPmSandboxSupport {
    agy_pm_sandbox_effective_support_with(
        std::env::var(AGY_PM_SANDBOX_OPT_IN_ENV).ok().as_deref(),
        probe_agy_pm_sandbox_support(),
    )
}

fn normalized_components_lower(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().to_ascii_lowercase()),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect()
}

fn path_eq_ci(a: &Path, b: &Path) -> bool {
    a.is_absolute() == b.is_absolute()
        && normalized_components_lower(a) == normalized_components_lower(b)
}

fn path_starts_with_ci(path: &Path, prefix: &Path) -> bool {
    if path.is_absolute() != prefix.is_absolute() {
        return false;
    }
    let path_parts = normalized_components_lower(path);
    let prefix_parts = normalized_components_lower(prefix);
    path_parts.len() >= prefix_parts.len() && path_parts[..prefix_parts.len()] == prefix_parts[..]
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    MACOS_SYSTEM_ROOT_SYMLINKS
        .iter()
        .any(|root| path_eq_ci(path, Path::new(root)))
}

fn is_disallowed_leader_tmp_root(path: &Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    if DISALLOWED_LEADER_TMP_ROOTS
        .iter()
        .any(|root| path_eq_ci(path, Path::new(root)))
    {
        return true;
    }
    let normals = normalized_components_lower(path);
    normals.len() == 2 && matches!(normals[0].as_str(), "users" | "home")
}

fn validate_seatbelt_string(raw: &str, field: &'static str) -> Result<(), AgyPmSandboxError> {
    if raw.is_empty() {
        return Err(AgyPmSandboxError::InvalidPath {
            field,
            detail: "path must not be empty".to_string(),
        });
    }
    for ch in raw.chars() {
        if matches!(ch, '"' | '\\' | '\n' | '\r' | '\0' | '(' | ')' | ';') || ch.is_control() {
            return Err(AgyPmSandboxError::InvalidPath {
                field,
                detail: format!("path contains forbidden Seatbelt character: {ch:?}"),
            });
        }
    }
    Ok(())
}

fn normalize_lexical_absolute(
    path: &Path,
    field: &'static str,
) -> Result<PathBuf, AgyPmSandboxError> {
    let Some(raw) = path.to_str() else {
        return Err(AgyPmSandboxError::InvalidPath {
            field,
            detail: "path must be valid UTF-8".to_string(),
        });
    };
    validate_seatbelt_string(raw, field)?;
    if !path.is_absolute() {
        return Err(AgyPmSandboxError::InvalidPath {
            field,
            detail: format!("path must be absolute: {raw}"),
        });
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(AgyPmSandboxError::InvalidPath {
                    field,
                    detail: format!("path must not contain '..' traversal segments: {raw}"),
                });
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if let Some(norm_str) = normalized.to_str() {
        validate_seatbelt_string(norm_str, field)?;
    } else {
        return Err(AgyPmSandboxError::InvalidPath {
            field,
            detail: "normalized path is not valid UTF-8".to_string(),
        });
    }
    Ok(normalized)
}

fn resolve_checked_path(
    normalized: &Path,
    field: &'static str,
    must_exist: bool,
) -> Result<PathBuf, AgyPmSandboxError> {
    let mut prefix = PathBuf::new();
    let mut existing_prefix = PathBuf::new();
    let mut missing_tail: Vec<OsString> = Vec::new();
    let mut hit_missing = false;

    for component in normalized.components() {
        match component {
            Component::Prefix(p) => {
                prefix.push(p.as_os_str());
                existing_prefix.push(p.as_os_str());
                continue;
            }
            Component::RootDir => {
                prefix.push(Component::RootDir.as_os_str());
                existing_prefix.push(Component::RootDir.as_os_str());
                continue;
            }
            Component::CurDir | Component::ParentDir => continue,
            Component::Normal(part) => {
                if hit_missing {
                    missing_tail.push(part.to_os_string());
                    continue;
                }
                prefix.push(part);
                if is_macos_system_root_symlink(&prefix) {
                    existing_prefix = prefix.clone();
                    continue;
                }
                match fs::symlink_metadata(&prefix) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(AgyPmSandboxError::InvalidPath {
                                field,
                                detail: format!(
                                    "path must not traverse or target a symlink ({}): {}",
                                    prefix.display(),
                                    normalized.display()
                                ),
                            });
                        }
                        existing_prefix = prefix.clone();
                    }
                    Err(err) if must_exist => {
                        return Err(AgyPmSandboxError::InvalidPath {
                            field,
                            detail: format!(
                                "path component is not accessible ({}): {err}",
                                prefix.display()
                            ),
                        });
                    }
                    Err(_) => {
                        hit_missing = true;
                        missing_tail.push(part.to_os_string());
                    }
                }
            }
        }
    }

    let resolved = if hit_missing {
        let canon_base =
            fs::canonicalize(&existing_prefix).map_err(|err| AgyPmSandboxError::InvalidPath {
                field,
                detail: format!(
                    "ancestor failed canonicalization ({}): {err}",
                    existing_prefix.display()
                ),
            })?;
        let mut combined = canon_base;
        for part in missing_tail {
            combined.push(part);
        }
        combined
    } else {
        fs::canonicalize(normalized).map_err(|err| AgyPmSandboxError::InvalidPath {
            field,
            detail: format!(
                "path failed canonicalization ({}): {err}",
                normalized.display()
            ),
        })?
    };

    let Some(resolved_str) = resolved.to_str() else {
        return Err(AgyPmSandboxError::InvalidPath {
            field,
            detail: "resolved path is not valid UTF-8".to_string(),
        });
    };
    validate_seatbelt_string(resolved_str, field)?;
    Ok(resolved)
}

fn validate_leader_tmp_dir(
    path: &Path,
    workspace_root: Option<&Path>,
) -> Result<PathBuf, AgyPmSandboxError> {
    let normalized = normalize_lexical_absolute(path, "leader_tmp_dir")?;
    if is_disallowed_leader_tmp_root(&normalized) {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "leader_tmp_dir",
            detail: format!("disallowed root directory: {}", normalized.display()),
        });
    }
    let resolved = resolve_checked_path(&normalized, "leader_tmp_dir", true)?;
    if !resolved.is_dir() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "leader_tmp_dir",
            detail: format!("must be an existing directory: {}", resolved.display()),
        });
    }
    if is_disallowed_leader_tmp_root(&resolved) {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "leader_tmp_dir",
            detail: format!(
                "canonical target resolves to disallowed root: {}",
                resolved.display()
            ),
        });
    }
    if let Some(ws) = workspace_root {
        let ws_norm = normalize_lexical_absolute(ws, "workspace_root")?;
        let ws_resolved = fs::canonicalize(&ws_norm).unwrap_or(ws_norm);
        if path_starts_with_ci(&resolved, &ws_resolved)
            || path_starts_with_ci(&ws_resolved, &resolved)
        {
            return Err(AgyPmSandboxError::InvalidPath {
                field: "leader_tmp_dir",
                detail: format!(
                    "leader_tmp_dir ({}) must not overlap workspace_root ({})",
                    resolved.display(),
                    ws_resolved.display()
                ),
            });
        }
    }
    Ok(resolved)
}

fn validate_denied_read_path(path: &Path) -> Result<PathBuf, AgyPmSandboxError> {
    let normalized = normalize_lexical_absolute(path, "denied_read_paths")?;
    if normalized.parent().is_none() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "denied_read_paths",
            detail: "cannot deny root directory '/'".to_string(),
        });
    }
    let resolved = resolve_checked_path(&normalized, "denied_read_paths", false)?;
    if resolved.parent().is_none() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "denied_read_paths",
            detail: "canonical denied path resolves to '/'".to_string(),
        });
    }
    Ok(resolved)
}

pub fn resolve_default_denied_read_path(path: &Path) -> Option<PathBuf> {
    let normalized = normalize_lexical_absolute(path, "denied_read_paths").ok()?;
    normalized.parent()?;
    let resolved = match fs::canonicalize(&normalized) {
        Ok(canon) => canon,
        Err(_) => resolve_checked_path(&normalized, "denied_read_paths", false).ok()?,
    };
    resolved.parent()?;
    let resolved_str = resolved.to_str()?;
    validate_seatbelt_string(resolved_str, "denied_read_paths").ok()?;
    Some(resolved)
}

fn validate_allowed_read_subpath(
    path: &Path,
    denied_paths: &[PathBuf],
) -> Result<PathBuf, AgyPmSandboxError> {
    let normalized = normalize_lexical_absolute(path, "allowed_read_subpaths")?;
    if is_disallowed_leader_tmp_root(&normalized) {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "allowed_read_subpaths",
            detail: format!("disallowed root directory: {}", normalized.display()),
        });
    }
    let resolved = resolve_checked_path(&normalized, "allowed_read_subpaths", false)?;
    if is_disallowed_leader_tmp_root(&resolved) {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "allowed_read_subpaths",
            detail: format!(
                "canonical allowed path resolves to disallowed root: {}",
                resolved.display()
            ),
        });
    }
    let contained_in_denied = denied_paths
        .iter()
        .any(|denied| path_starts_with_ci(&resolved, denied) && !path_eq_ci(&resolved, denied));
    if !contained_in_denied {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "allowed_read_subpaths",
            detail: format!(
                "allowed_read_subpaths entry ({}) must be strictly inside a denied_read_paths root",
                resolved.display()
            ),
        });
    }
    if let Some(conflict) = denied_paths
        .iter()
        .find(|denied| path_starts_with_ci(denied, &resolved))
    {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "allowed_read_subpaths",
            detail: format!(
                "allowed_read_subpaths entry ({}) must not equal or widen denied path ({})",
                resolved.display(),
                conflict.display()
            ),
        });
    }
    Ok(resolved)
}

pub fn resolve_default_allowed_read_subpath(path: &Path) -> Option<PathBuf> {
    let normalized = normalize_lexical_absolute(path, "allowed_read_subpaths").ok()?;
    if is_disallowed_leader_tmp_root(&normalized) {
        return None;
    }
    let resolved = resolve_checked_path(&normalized, "allowed_read_subpaths", false).ok()?;
    if is_disallowed_leader_tmp_root(&resolved) {
        return None;
    }
    Some(resolved)
}

fn collect_metadata_ancestors(denied_paths: &[PathBuf], allowed_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut ancestors = Vec::new();
    for allowed in allowed_paths {
        let outermost_denied = denied_paths
            .iter()
            .filter(|denied| path_starts_with_ci(allowed, denied) && !path_eq_ci(allowed, denied))
            .min_by_key(|denied| normalized_components_lower(denied).len());
        let Some(denied_root) = outermost_denied else {
            continue;
        };
        let mut chain = Vec::new();
        let mut cursor = allowed.parent();
        while let Some(dir) = cursor {
            chain.push(dir.to_path_buf());
            if path_eq_ci(dir, denied_root) {
                break;
            }
            cursor = dir.parent();
        }
        chain.reverse();
        for dir in chain {
            push_unique_path(&mut ancestors, dir);
        }
    }
    ancestors
}

fn push_unique_path(out: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

pub fn build_seatbelt_profile(config: &AgyPmSandboxConfig) -> Result<String, AgyPmSandboxError> {
    let canon_leader_tmp =
        validate_leader_tmp_dir(&config.leader_tmp_dir, config.workspace_root.as_deref())?;
    let mut denied_paths = Vec::with_capacity(config.denied_read_paths.len());
    for raw_path in &config.denied_read_paths {
        let resolved = validate_denied_read_path(raw_path)?;
        push_unique_path(&mut denied_paths, resolved);
    }
    let mut allowed_paths = Vec::with_capacity(config.allowed_read_subpaths.len());
    for raw_path in &config.allowed_read_subpaths {
        let resolved = validate_allowed_read_subpath(raw_path, &denied_paths)?;
        push_unique_path(&mut allowed_paths, resolved);
    }
    let metadata_ancestors = collect_metadata_ancestors(&denied_paths, &allowed_paths);

    let mut out = String::new();
    out.push_str("(version 1)\n");
    out.push_str("(deny default)\n");
    out.push_str("(allow process*)\n");
    out.push_str("(allow sysctl-read)\n");
    out.push_str("(allow mach-lookup\n");
    for service in ALLOWED_MACH_LOOKUP_SERVICES {
        out.push_str(&format!("  (global-name \"{service}\")\n"));
    }
    out.push_str(")\n");
    out.push_str("(allow file-read*)\n");
    if !denied_paths.is_empty() {
        out.push_str("(deny file-read*\n");
        for denied in &denied_paths {
            let escaped = denied
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "denied_read_paths",
                    detail: "validated path is not UTF-8".to_string(),
                })?;
            out.push_str(&format!("  (subpath \"{escaped}\")\n"));
        }
        out.push_str(")\n");
    }
    if !metadata_ancestors.is_empty() {
        out.push_str("(allow file-read-metadata\n");
        for ancestor in &metadata_ancestors {
            let escaped = ancestor
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "allowed_read_subpaths",
                    detail: "validated metadata ancestor is not UTF-8".to_string(),
                })?;
            out.push_str(&format!("  (literal \"{escaped}\")\n"));
        }
        out.push_str(")\n");
    }
    if !allowed_paths.is_empty() {
        out.push_str("(allow file-read*\n");
        for allowed in &allowed_paths {
            let escaped = allowed
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "allowed_read_subpaths",
                    detail: "validated allowed path is not UTF-8".to_string(),
                })?;
            out.push_str(&format!("  (subpath \"{escaped}\")\n"));
        }
        out.push_str(")\n");
    }
    let leader_str = canon_leader_tmp
        .to_str()
        .ok_or_else(|| AgyPmSandboxError::InvalidPath {
            field: "leader_tmp_dir",
            detail: "validated path is not UTF-8".to_string(),
        })?;
    out.push_str("(allow file-write*\n");
    out.push_str(&format!("  (subpath \"{leader_str}\")\n"));
    out.push_str("  (literal \"/dev/null\")\n");
    out.push_str("  (literal \"/dev/tty\")\n");
    out.push_str("  (literal \"/dev/urandom\")\n");
    out.push_str(")\n");
    out.push_str("(allow network-bind (local ip \"localhost:*\"))\n");
    out.push_str("(allow network-inbound (local ip \"localhost:*\"))\n");
    match &config.network_policy {
        AgyPmNetworkPolicy::StrictLoopbackOnly {
            allowed_loopback_ports,
        } => {
            let mut ports: Vec<u16> = allowed_loopback_ports
                .iter()
                .copied()
                .filter(|port| *port != 0)
                .collect();
            ports.sort_unstable();
            ports.dedup();
            for port in ports {
                out.push_str(&format!(
                    "(allow network-outbound (remote tcp \"localhost:{port}\"))\n"
                ));
            }
        }
        AgyPmNetworkPolicy::AgyModelApiAndLoopback => {
            out.push_str("(allow network-outbound (remote ip \"localhost:*\"))\n");
            out.push_str("(allow network-outbound (remote tcp \"*:443\"))\n");
            out.push_str("(allow network-outbound (remote udp \"*:53\"))\n");
            out.push_str(
                "(allow network-outbound (remote unix-socket (path-literal \"/var/run/mDNSResponder\")))\n",
            );
            out.push_str(
                "(allow network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))\n",
            );
        }
    }
    Ok(out)
}

#[derive(Debug)]
pub struct SandboxProfileGuard {
    path: PathBuf,
}

impl SandboxProfileGuard {
    pub fn write_profile(profile_text: &str) -> Result<Self, AgyPmSandboxError> {
        let dir = std::env::temp_dir();
        let file_name = format!("af-agy-pm-sb-{}-{}.sb", std::process::id(), Uuid::new_v4());
        let path = dir.join(file_name);

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).map_err(|err| AgyPmSandboxError::Io {
            context: "create profile file",
            detail: err.to_string(),
        })?;
        file.write_all(profile_text.as_bytes())
            .and_then(|()| file.flush())
            .map_err(|err| {
                let _ = fs::remove_file(&path);
                AgyPmSandboxError::Io {
                    context: "write profile file",
                    detail: err.to_string(),
                }
            })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|err| {
                let _ = fs::remove_file(&path);
                AgyPmSandboxError::Io {
                    context: "chmod 0600 profile file",
                    detail: err.to_string(),
                }
            })?;
        }
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SandboxProfileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Debug)]
pub struct SandboxLeaderTmpGuard {
    path: PathBuf,
}

impl SandboxLeaderTmpGuard {
    pub fn create() -> Result<Self, AgyPmSandboxError> {
        let base = std::env::temp_dir();
        let dir = base.join(format!(
            "af-agy-pm-tmp-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir(&dir).map_err(|err| AgyPmSandboxError::Io {
            context: "create leader tmp dir",
            detail: err.to_string(),
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
                let _ = fs::remove_dir_all(&dir);
                AgyPmSandboxError::Io {
                    context: "chmod 0700 leader tmp dir",
                    detail: err.to_string(),
                }
            })?;
        }
        let canon = fs::canonicalize(&dir).map_err(|err| {
            let _ = fs::remove_dir_all(&dir);
            AgyPmSandboxError::Io {
                context: "canonicalize leader tmp dir",
                detail: err.to_string(),
            }
        })?;
        Ok(Self { path: canon })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SandboxLeaderTmpGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn is_sandbox_exec_program(program: &OsStr) -> bool {
    Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.eq_ignore_ascii_case("sandbox-exec"))
}

pub fn build_sandbox_exec_argv(
    profile_path: &Path,
    program: &OsStr,
    args: &[OsString],
) -> Result<(PathBuf, Vec<OsString>), AgyPmSandboxError> {
    if program.is_empty() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "program",
            detail: "program must not be empty".to_string(),
        });
    }
    if is_sandbox_exec_program(program) {
        return Err(AgyPmSandboxError::NestedSandboxRejected);
    }
    let mut wrapped_args = Vec::with_capacity(args.len() + 4);
    wrapped_args.push(OsString::from("-f"));
    wrapped_args.push(profile_path.as_os_str().to_os_string());
    wrapped_args.push(OsString::from("--"));
    wrapped_args.push(program.to_os_string());
    wrapped_args.extend(args.iter().cloned());
    Ok((PathBuf::from(MACOS_SANDBOX_EXEC_BIN), wrapped_args))
}

fn require_sandbox_support(support: AgyPmSandboxSupport) -> Result<(), AgyPmSandboxError> {
    match support {
        AgyPmSandboxSupport::Supported => Ok(()),
        AgyPmSandboxSupport::Unsupported(reason) => Err(AgyPmSandboxError::Unavailable {
            reason,
            message: support.diagnostic_message().to_string(),
        }),
    }
}

pub fn wrap_std_command_with_support(
    program: &OsStr,
    args: &[OsString],
    config: &AgyPmSandboxConfig,
    support: AgyPmSandboxSupport,
) -> Result<(std::process::Command, SandboxProfileGuard), AgyPmSandboxError> {
    require_sandbox_support(support)?;
    let canon_leader_tmp =
        validate_leader_tmp_dir(&config.leader_tmp_dir, config.workspace_root.as_deref())?;
    let profile_text = build_seatbelt_profile(config)?;
    let guard = SandboxProfileGuard::write_profile(&profile_text)?;
    let (wrapper_bin, wrapper_args) = build_sandbox_exec_argv(guard.path(), program, args)?;
    let mut cmd = std::process::Command::new(wrapper_bin);
    cmd.args(wrapper_args);
    cmd.env("TMPDIR", canon_leader_tmp);
    Ok((cmd, guard))
}

pub fn wrap_tokio_command_with_options(
    command: tokio::process::Command,
    config: &AgyPmSandboxConfig,
    support: AgyPmSandboxSupport,
    clear_inherited_env: bool,
) -> Result<(tokio::process::Command, SandboxProfileGuard), AgyPmSandboxError> {
    require_sandbox_support(support)?;
    let canon_leader_tmp =
        validate_leader_tmp_dir(&config.leader_tmp_dir, config.workspace_root.as_deref())?;
    let profile_text = build_seatbelt_profile(config)?;
    let std_cmd = command.as_std();
    let program = std_cmd.get_program().to_os_string();
    let args: Vec<OsString> = std_cmd.get_args().map(OsStr::to_os_string).collect();
    let guard = SandboxProfileGuard::write_profile(&profile_text)?;
    let (wrapper_bin, wrapper_args) = build_sandbox_exec_argv(guard.path(), &program, &args)?;

    let mut wrapped = tokio::process::Command::new(wrapper_bin);
    wrapped.args(wrapper_args);
    if let Some(dir) = std_cmd.get_current_dir() {
        wrapped.current_dir(dir);
    }
    if clear_inherited_env {
        wrapped.env_clear();
    }
    for (key, value) in std_cmd.get_envs() {
        match value {
            Some(val) => {
                wrapped.env(key, val);
            }
            None => {
                wrapped.env_remove(key);
            }
        }
    }
    wrapped.env("TMPDIR", canon_leader_tmp);
    Ok((wrapped, guard))
}

pub fn wrap_tokio_command_with_support(
    command: tokio::process::Command,
    config: &AgyPmSandboxConfig,
    support: AgyPmSandboxSupport,
) -> Result<(tokio::process::Command, SandboxProfileGuard), AgyPmSandboxError> {
    wrap_tokio_command_with_options(command, config, support, false)
}

pub fn wrap_tokio_command(
    command: tokio::process::Command,
    config: &AgyPmSandboxConfig,
) -> Result<(tokio::process::Command, SandboxProfileGuard), AgyPmSandboxError> {
    wrap_tokio_command_with_support(command, config, probe_agy_pm_sandbox_support())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "af-agy-sb-unit-{label}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn constants_and_unship_trigger_are_populated() {
        assert_eq!(AGY_PM_SANDBOX_OPT_IN_ENV, "AFDESK_AGY_PM_SANDBOX");
        assert_eq!(
            AGY_PM_SANDBOX_UNAVAILABLE_CODE,
            "agy_pm_sandbox_unavailable"
        );
        assert!(UNSHIP_TRIGGER.contains("agy_sandbox_profile.rs"));
        assert!(UNSHIP_TRIGGER.contains("providers/mod.rs"));
        assert!(UNSHIP_TRIGGER.contains("agy_acp.rs"));
        assert!(UNSHIP_TRIGGER.contains("capability/misc.rs"));
        assert!(UNSHIP_TRIGGER.contains("agy_pm_sandbox_e2e.rs"));
    }

    #[test]
    fn probe_and_effective_support_fail_closed_across_all_gates() {
        let temp = make_temp_dir("probe");
        let fake_bin = temp.join("sandbox-exec");
        fs::write(&fake_bin, "#!/bin/sh\nexit 0\n").expect("write fake bin");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        let host_ok = probe_agy_pm_sandbox_support_with(true, &fake_bin, None, None);
        assert_eq!(host_ok, AgyPmSandboxSupport::Supported);
        assert_eq!(
            agy_pm_sandbox_effective_support_with(None, host_ok),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled)
        );
        assert_eq!(
            agy_pm_sandbox_effective_support_with(Some("0"), host_ok),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled)
        );
        assert_eq!(
            agy_pm_sandbox_effective_support_with(Some("1"), host_ok),
            AgyPmSandboxSupport::Supported
        );

        let class_b_off = probe_agy_pm_sandbox_support_with(true, &fake_bin, Some("1"), None);
        assert_eq!(
            class_b_off,
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
        );
        assert_eq!(
            agy_pm_sandbox_effective_support_with(Some("1"), class_b_off),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
        );
        assert_eq!(
            probe_agy_pm_sandbox_support_with(true, &fake_bin, None, Some("1")),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
        );
        assert_eq!(
            probe_agy_pm_sandbox_support_with(false, &fake_bin, None, None),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::UnsupportedPlatform)
        );
        assert_eq!(
            probe_agy_pm_sandbox_support_with(true, &temp.join("missing"), None, None),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing)
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn build_seatbelt_profile_generates_narrow_mach_and_explicit_network_policies() {
        let root = make_temp_dir("profile");
        let leader = root.join("leader-tmp");
        let repo = root.join("repo");
        let neighbor = root.join("neighbor-repo");
        let db = root.join("data/agentflow.db");
        fs::create_dir_all(&leader).expect("leader");
        fs::create_dir_all(&repo).expect("repo");
        fs::create_dir_all(&neighbor).expect("neighbor");
        fs::create_dir_all(root.join("data")).expect("data");

        let strict_cfg = AgyPmSandboxConfig {
            leader_tmp_dir: leader.clone(),
            workspace_root: Some(repo.clone()),
            denied_read_paths: vec![neighbor.clone(), db.clone(), neighbor.clone()],
            allowed_read_subpaths: vec![],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![8443, 0, 8443, 9123],
            },
        };
        let strict = build_seatbelt_profile(&strict_cfg).expect("build strict profile");
        let canon_leader = fs::canonicalize(&leader).expect("canon leader");
        let canon_neighbor = fs::canonicalize(&neighbor).expect("canon neighbor");
        let canon_data = fs::canonicalize(root.join("data")).expect("canon data");
        let expected_db = canon_data.join("agentflow.db");

        assert!(strict.starts_with("(version 1)\n(deny default)\n"));
        assert!(strict.contains("(allow process*)\n"));
        assert!(strict.contains("(allow sysctl-read)\n"));
        assert!(strict.contains("(allow mach-lookup\n"));
        assert!(!strict.contains("(allow mach*)"));
        assert!(!strict.contains("(allow ipc*)"));
        assert!(strict.contains("(allow file-read*)\n"));
        assert!(strict.contains(&format!("  (subpath \"{}\")\n", canon_neighbor.display())));
        assert_eq!(
            strict
                .matches(&format!("(subpath \"{}\")", canon_neighbor.display()))
                .count(),
            1
        );
        assert!(strict.contains(&format!("  (subpath \"{}\")\n", expected_db.display())));
        assert!(strict.contains(&format!("  (subpath \"{}\")\n", canon_leader.display())));
        assert!(strict.contains("  (literal \"/dev/null\")\n"));
        assert!(strict.contains("  (literal \"/dev/tty\")\n"));
        assert!(strict.contains("  (literal \"/dev/urandom\")\n"));
        assert!(strict.contains("(allow network-bind (local ip \"localhost:*\"))\n"));
        assert!(strict.contains("(allow network-inbound (local ip \"localhost:*\"))\n"));
        assert!(strict.contains("(allow network-outbound (remote tcp \"localhost:8443\"))\n"));
        assert!(strict.contains("(allow network-outbound (remote tcp \"localhost:9123\"))\n"));
        assert!(!strict.contains("(allow network-outbound (remote ip \"localhost:*\"))"));
        assert!(!strict.contains("*:443"));

        let api_cfg = AgyPmSandboxConfig {
            leader_tmp_dir: leader,
            workspace_root: Some(repo),
            denied_read_paths: vec![],
            allowed_read_subpaths: vec![],
            network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback,
        };
        let api = build_seatbelt_profile(&api_cfg).expect("build api profile");
        assert!(api.contains("(allow network-outbound (remote ip \"localhost:*\"))\n"));
        assert!(api.contains("(allow network-outbound (remote tcp \"*:443\"))\n"));
        assert!(api.contains("(allow network-outbound (remote udp \"*:53\"))\n"));
        assert!(!api.contains("(allow network-outbound (remote ip \"*:53\"))"));
        assert!(api.contains("/var/run/mDNSResponder"));
        assert!(!api.contains("(allow mach*)"));
        assert!(!api.contains("(allow ipc*)"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_validation_rejects_injection_traversal_relative_overlap_and_symlinks() {
        let root = make_temp_dir("inject");
        let leader = root.join("leader-tmp");
        let repo = root.join("repo");
        let nested_in_repo = repo.join("sub-tmp");
        fs::create_dir_all(&leader).expect("leader");
        fs::create_dir_all(&nested_in_repo).expect("nested_in_repo");

        for bad in [
            PathBuf::from("relative/path"),
            PathBuf::from("/tmp/a/../b"),
            PathBuf::from("/tmp/bad\"quote"),
            PathBuf::from("/tmp/bad\nnewline"),
            PathBuf::from("/tmp/bad\rreturn"),
            PathBuf::from("/tmp/bad\0nul"),
            PathBuf::from("/tmp/bad(paren)"),
            PathBuf::from("/tmp/bad;semi"),
            PathBuf::from("/tmp/bad\\slash"),
            PathBuf::from("/"),
        ] {
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: leader.clone(),
                workspace_root: None,
                denied_read_paths: vec![bad.clone()],
                allowed_read_subpaths: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err(&format!("must reject denied path {}", bad.display()));
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        for bad_leader in [
            PathBuf::from("/"),
            PathBuf::from("/tmp"),
            PathBuf::from("/var/tmp"),
            PathBuf::from("/Users/example"),
            root.join("missing-leader"),
        ] {
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: bad_leader.clone(),
                workspace_root: None,
                denied_read_paths: vec![],
                allowed_read_subpaths: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err(&format!("must reject leader tmp {}", bad_leader.display()));
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        for overlapping in [repo.clone(), nested_in_repo, root.clone()] {
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: overlapping.clone(),
                workspace_root: Some(repo.clone()),
                denied_read_paths: vec![],
                allowed_read_subpaths: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err(&format!(
                "must reject leader_tmp_dir overlapping workspace_root: {}",
                overlapping.display()
            ));
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = root.join("outside-target");
            fs::create_dir_all(&outside).expect("outside");
            let sym_leader = root.join("sym-leader");
            symlink(&outside, &sym_leader).expect("symlink leader");
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: sym_leader,
                workspace_root: None,
                denied_read_paths: vec![],
                allowed_read_subpaths: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err("must reject symlinked leader_tmp_dir");
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);

            let sym_denied = root.join("sym-denied");
            symlink(&outside, &sym_denied).expect("symlink denied");
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: leader.clone(),
                workspace_root: None,
                denied_read_paths: vec![sym_denied],
                allowed_read_subpaths: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err("must reject symlinked denied_read_paths");
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn allowed_read_subpaths_emit_after_deny_with_metadata_ancestors_and_reject_escapes() {
        let root = make_temp_dir("allow-holes");
        let leader = root.join("leader-tmp");
        let data = root.join("desk-data");
        let skills = data.join("skills-readonly");
        let skill_mcp = data.join("tmp").join("af-skill-mcp-123");
        let deeper_deny = skills.join("secret-sub");
        let outside = root.join("outside");
        for dir in [&leader, &skills, &skill_mcp, &deeper_deny, &outside] {
            fs::create_dir_all(dir).expect("mkdir");
        }

        let profile = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: leader.clone(),
            workspace_root: None,
            denied_read_paths: vec![data.clone()],
            allowed_read_subpaths: vec![skills.clone(), skill_mcp.clone(), skills.clone()],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![],
            },
        })
        .expect("valid narrow allow-list inside denied data_dir");

        let canon_data = fs::canonicalize(&data).expect("canon data");
        let canon_tmp = fs::canonicalize(data.join("tmp")).expect("canon tmp");
        let canon_skills = fs::canonicalize(&skills).expect("canon skills");
        let canon_skill_mcp = fs::canonicalize(&skill_mcp).expect("canon skill_mcp");

        let deny_idx = profile
            .find(&format!(
                "(deny file-read*\n  (subpath \"{}\")\n)",
                canon_data.display()
            ))
            .expect("deny block present");
        let meta_idx = profile
            .find("(allow file-read-metadata\n")
            .expect("metadata ancestor block present");
        let allow_idx = profile
            .rfind("(allow file-read*\n")
            .expect("allow subpath block present");
        assert!(deny_idx < meta_idx && meta_idx < allow_idx);
        assert!(profile.contains(&format!("  (literal \"{}\")\n", canon_data.display())));
        assert!(profile.contains(&format!("  (literal \"{}\")\n", canon_tmp.display())));
        assert!(profile.contains(&format!("  (subpath \"{}\")\n", canon_skills.display())));
        assert!(profile.contains(&format!("  (subpath \"{}\")\n", canon_skill_mcp.display())));
        assert!(!profile.contains(&format!("  (subpath \"{}\")\n", canon_tmp.display())));

        for (bad_denied, bad_allowed, label) in [
            (
                vec![data.clone()],
                vec![data.clone()],
                "equal to denied root",
            ),
            (
                vec![data.clone()],
                vec![outside.clone()],
                "outside denied root",
            ),
            (vec![], vec![skills.clone()], "no denied roots at all"),
            (
                vec![data.clone(), deeper_deny.clone()],
                vec![skills.clone()],
                "widens deeper denied path",
            ),
            (
                vec![data.clone()],
                vec![data.join("skills-readonly/../secrets.json")],
                "traversal segment",
            ),
        ] {
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: leader.clone(),
                workspace_root: None,
                denied_read_paths: bad_denied,
                allowed_read_subpaths: bad_allowed,
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err(&format!("must reject {label}"));
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let sym_allowed = data.join("sym-allow");
            symlink(&outside, &sym_allowed).expect("symlink allow");
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: leader,
                workspace_root: None,
                denied_read_paths: vec![data],
                allowed_read_subpaths: vec![sym_allowed],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err("must reject symlinked allowed_read_subpaths");
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn profile_guard_creates_0600_file_and_cleans_up_on_drop() {
        let profile_path = {
            let guard = SandboxProfileGuard::write_profile("(version 1)\n(deny default)\n")
                .expect("write guard");
            let path = guard.path().to_path_buf();
            assert!(path.is_file());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
            path
        };
        assert!(!profile_path.exists());
    }

    #[test]
    fn nested_sandbox_exec_is_rejected() {
        let err = build_sandbox_exec_argv(
            Path::new("/tmp/test.sb"),
            OsStr::new("/usr/bin/sandbox-exec"),
            &[OsString::from("-f"), OsString::from("/tmp/other.sb")],
        )
        .expect_err("nested sandbox-exec must fail closed");
        assert!(matches!(err, AgyPmSandboxError::NestedSandboxRejected));
        assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
    }
}
