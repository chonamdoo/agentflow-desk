use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use tokio::process::Command;
use uuid::Uuid;

pub use crate::agy_sandbox_support::agy_pm_sandbox_support_for_opt_in;
pub use crate::agy_sandbox_support::{
    AGY_PM_SANDBOX_OPT_IN_ENV, AgyPmSandboxSupport, AgyPmSandboxUnsupportedReason,
    MACOS_SANDBOX_EXEC_BIN, agy_pm_sandbox_effective_support_with, agy_pm_sandbox_support_for_desk,
    is_agy_pm_sandbox_opted_in_value, probe_agy_pm_sandbox_support,
};
#[cfg(any(test, feature = "test-support"))]
pub use crate::agy_sandbox_support::{
    agy_pm_sandbox_effective_support, probe_agy_pm_sandbox_support_with,
};

pub const AGY_PM_SANDBOX_UNAVAILABLE_CODE: &str = "agy_pm_sandbox_unavailable";

pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs, its export in server-rs/crates/af-desk-server/src/providers/mod.rs, its host-context wiring in server-rs/crates/af-desk-server/src/routes_batch3/mod.rs, server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs, server-rs/crates/af-desk-server/src/server.rs, and server-rs/crates/af-desk-server/src/providers/drivers.rs, agy_routing::RoutingMcpServer::port in server-rs/crates/af-desk-server/src/agy_routing.rs, its spawn wrapping in server-rs/crates/af-desk-server/src/agy_acp.rs (restoring the fail-closed CAPABILITY_UNAVAILABLE_CODE reject), its probe in server-rs/crates/af-desk-server/src/capability/misc.rs, server-rs/crates/af-desk-server/tests/agy_pm_sandbox_e2e.rs, and its CI entry in tools/check-adr-ci.sh and tools/test-check-adr-ci-ssot.sh when upstream agy CLI ships a native read-only permission lock that enforces filesystem and network isolation without an OS Seatbelt wrapper.";

const MACOS_SYSTEM_ROOT_SYMLINKS: &[&str] = &["/tmp", "/var", "/etc"];

const BASE_ALLOWED_MACH_LOOKUP_SERVICES: &[&str] = &[
    "com.apple.SystemConfiguration.configd",
    "com.apple.SystemConfiguration.DNSConfiguration",
    "com.apple.trustd",
    "com.apple.trustd.agent",
    "com.apple.TrustEvaluationAgent",
    "com.apple.logd",
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.notification_center",
    "com.apple.cfprefsd.daemon",
    "com.apple.cfprefsd.agent",
    "com.apple.dnssd.service",
];

const KEYCHAIN_MACH_LOOKUP_SERVICES: &[&str] =
    &["com.apple.SecurityServer", "com.apple.securityd.xpc"];

const STRIPPED_DESK_SECRET_ENV_KEYS: &[&str] = &[
    crate::config::TOKEN_ENV_VAR,
    "AF_DESK_TOKEN",
    "CODEDEN_TOKEN",
    "AFDESK_VAULT_KEY",
    "AF_VAULT_KEY",
];

const HOME_SENSITIVE_CREDENTIAL_SUBPATHS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gh",
    ".config/gcloud",
    ".config/op",
    ".config/helm",
    ".kube",
    ".docker",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".claude.json",
    ".gradle/gradle.properties",
    ".android",
    ".azure",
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgyPmSandboxHostContext {
    pub data_dir: Option<PathBuf>,
    pub lock_home: Option<PathBuf>,
    pub token_file: Option<PathBuf>,
    pub desk_port: Option<u16>,
    pub attach_port: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgyPmSandboxTurnInputs {
    pub attachment_paths: Vec<PathBuf>,
    pub extra_readable_dirs: Vec<PathBuf>,
    pub skill_mcp_args: Vec<String>,
    pub skill_mcp_config_path: Option<PathBuf>,
    pub allow_skill_catalog_unix_socket: bool,
    pub staged_skills_dir_name: Option<String>,
    pub allowed_loopback_ports: Vec<u16>,
    pub denied_home_dirs: Vec<&'static str>,
    pub private_state_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultAgyReadPolicy {
    pub denied_read_paths: Vec<PathBuf>,
    pub allowed_read_subpaths: Vec<PathBuf>,
    pub allow_keychain_auth: bool,
}

#[derive(Debug)]
pub struct AgyPmSandboxSession {
    _profile_guard: SandboxProfileGuard,
    leader_tmp_guard: Option<SandboxLeaderTmpGuard>,
    allowed_loopback_ports: Vec<u16>,
}

impl AgyPmSandboxSession {
    pub fn private_dir(&self) -> Option<&Path> {
        self.leader_tmp_guard
            .as_ref()
            .map(SandboxLeaderTmpGuard::path)
    }

    pub fn allows_loopback_port(&self, port: u16) -> bool {
        port != 0 && self.allowed_loopback_ports.contains(&port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgyPmNetworkPolicy {
    StrictLoopbackOnly {
        allowed_loopback_ports: Vec<u16>,
    },
    AgyModelApiAndLoopback {
        allowed_loopback_ports: Vec<u16>,
        allow_keychain_auth: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyPmSandboxConfig {
    pub leader_tmp_dir: PathBuf,
    pub workspace_root: Option<PathBuf>,
    pub denied_read_paths: Vec<PathBuf>,
    pub allowed_read_subpaths: Vec<PathBuf>,
    pub denied_loopback_ports: Vec<u16>,
    pub network_policy: AgyPmNetworkPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgyPmSandboxError {
    #[error("{message}")]
    Unavailable {
        reason: AgyPmSandboxUnsupportedReason,
        message: String,
    },
    #[error("Invalid Antigravity PM sandbox path for {field}: {detail}")]
    InvalidPath { field: &'static str, detail: String },
    #[error("Nested sandbox-exec wrapping is forbidden for Antigravity PM sandbox")]
    NestedSandboxRejected,
    #[error("Antigravity PM sandbox {context} failed: {detail}")]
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

pub fn parse_token_file_arg_from<I, S>(args: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let Some(raw) = arg.as_ref().to_str() else {
            continue;
        };
        if raw == "--token-file" {
            if let Some(next) = iter.next() {
                let p = PathBuf::from(next.as_ref());
                if !p.as_os_str().is_empty() {
                    return Some(p);
                }
            }
        } else if let Some(val) = raw.strip_prefix("--token-file=")
            && !val.trim().is_empty()
        {
            return Some(PathBuf::from(val));
        }
    }
    None
}

pub fn parse_token_file_from_process_args() -> Option<PathBuf> {
    parse_token_file_arg_from(std::env::args_os().skip(1))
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

pub fn path_eq_ci(a: &Path, b: &Path) -> bool {
    a.is_absolute() == b.is_absolute()
        && normalized_components_lower(a) == normalized_components_lower(b)
}

pub fn path_starts_with_ci(path: &Path, prefix: &Path) -> bool {
    if path.is_absolute() != prefix.is_absolute() {
        return false;
    }
    let path_parts = normalized_components_lower(path);
    let prefix_parts = normalized_components_lower(prefix);
    path_parts.len() >= prefix_parts.len() && path_parts[..prefix_parts.len()] == prefix_parts[..]
}

fn strip_prefix_ci_components(path: &Path, prefix: &Path) -> Option<Vec<String>> {
    if !path_starts_with_ci(path, prefix) {
        return None;
    }
    let path_parts = normalized_components_lower(path);
    let prefix_parts = normalized_components_lower(prefix);
    Some(path_parts[prefix_parts.len()..].to_vec())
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
        if matches!(ch, '\n' | '\r' | '\0') || ch.is_control() {
            return Err(AgyPmSandboxError::InvalidPath {
                field,
                detail: format!("path contains forbidden control character: {ch:?}"),
            });
        }
    }
    Ok(())
}

fn escape_seatbelt_string(raw: &str, field: &'static str) -> Result<String, AgyPmSandboxError> {
    validate_seatbelt_string(raw, field)?;
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            other => escaped.push(other),
        }
    }
    Ok(escaped)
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

fn canonicalize_with_dangling_tail(
    path: &Path,
    field: &'static str,
) -> Result<PathBuf, AgyPmSandboxError> {
    let mut tail_rev: Vec<OsString> = Vec::new();
    let mut cursor = path.to_path_buf();
    loop {
        match fs::canonicalize(&cursor) {
            Ok(canon_base) => {
                let mut combined = canon_base;
                for part in tail_rev.into_iter().rev() {
                    combined.push(part);
                }
                return Ok(combined);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let (Some(name), Some(parent)) = (cursor.file_name(), cursor.parent()) {
                    tail_rev.push(name.to_os_string());
                    cursor = parent.to_path_buf();
                } else {
                    return Err(AgyPmSandboxError::InvalidPath {
                        field,
                        detail: format!("path failed canonicalization ({}): {err}", path.display()),
                    });
                }
            }
            Err(err) => {
                return Err(AgyPmSandboxError::InvalidPath {
                    field,
                    detail: format!("path failed canonicalization ({}): {err}", path.display()),
                });
            }
        }
    }
}

fn resolve_checked_path(
    normalized: &Path,
    field: &'static str,
    must_exist: bool,
    reject_symlinks: bool,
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
                        if reject_symlinks && meta.file_type().is_symlink() {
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
        match fs::canonicalize(&existing_prefix) {
            Ok(canon_base) => {
                let mut combined = canon_base;
                for part in missing_tail {
                    combined.push(part);
                }
                combined
            }
            Err(err) if !reject_symlinks && err.kind() == std::io::ErrorKind::NotFound => {
                canonicalize_with_dangling_tail(normalized, field)?
            }
            Err(err) => {
                return Err(AgyPmSandboxError::InvalidPath {
                    field,
                    detail: format!(
                        "ancestor failed canonicalization ({}): {err}",
                        existing_prefix.display()
                    ),
                });
            }
        }
    } else {
        match fs::canonicalize(normalized) {
            Ok(canon) => canon,
            Err(err) if !reject_symlinks && err.kind() == std::io::ErrorKind::NotFound => {
                canonicalize_with_dangling_tail(normalized, field)?
            }
            Err(err) => {
                return Err(AgyPmSandboxError::InvalidPath {
                    field,
                    detail: format!(
                        "path failed canonicalization ({}): {err}",
                        normalized.display()
                    ),
                });
            }
        }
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
    let resolved = resolve_checked_path(&normalized, "leader_tmp_dir", true, true)?;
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

fn validate_denied_read_path(
    path: &Path,
    reject_symlinks: bool,
) -> Result<PathBuf, AgyPmSandboxError> {
    let normalized = normalize_lexical_absolute(path, "denied_read_paths")?;
    if normalized.parent().is_none() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "denied_read_paths",
            detail: "cannot deny root directory '/'".to_string(),
        });
    }
    let resolved = resolve_checked_path(&normalized, "denied_read_paths", false, reject_symlinks)?;
    if resolved.parent().is_none() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "denied_read_paths",
            detail: "canonical denied path resolves to '/'".to_string(),
        });
    }
    Ok(resolved)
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
    let resolved = resolve_checked_path(&normalized, "allowed_read_subpaths", false, true)?;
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

fn resolve_default_allowed_read_subpath(path: &Path) -> Option<PathBuf> {
    let normalized = normalize_lexical_absolute(path, "allowed_read_subpaths").ok()?;
    if is_disallowed_leader_tmp_root(&normalized) {
        return None;
    }
    let resolved = resolve_checked_path(&normalized, "allowed_read_subpaths", false, true).ok()?;
    if is_disallowed_leader_tmp_root(&resolved) {
        return None;
    }
    Some(resolved)
}

fn push_unique_path(out: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !out.iter().any(|existing| path_eq_ci(existing, &candidate)) {
        out.push(candidate);
    }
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

fn build_seatbelt_profile_with_leader(
    config: &AgyPmSandboxConfig,
) -> Result<(String, PathBuf), AgyPmSandboxError> {
    build_seatbelt_profile_with_leader_and_socket(config, None, None)
}

fn build_seatbelt_profile_with_leader_and_socket(
    config: &AgyPmSandboxConfig,
    allowed_unix_socket: Option<&Path>,
    writable_private_state_dir: Option<&Path>,
) -> Result<(String, PathBuf), AgyPmSandboxError> {
    let canon_leader_tmp =
        validate_leader_tmp_dir(&config.leader_tmp_dir, config.workspace_root.as_deref())?;
    let mut denied_paths = Vec::with_capacity(config.denied_read_paths.len());
    for raw_path in &config.denied_read_paths {
        let resolved = validate_denied_read_path(raw_path, false)?;
        push_unique_path(&mut denied_paths, resolved);
    }
    let mut allowed_paths = Vec::with_capacity(config.allowed_read_subpaths.len());
    for raw_path in &config.allowed_read_subpaths {
        let resolved = validate_allowed_read_subpath(raw_path, &denied_paths)?;
        push_unique_path(&mut allowed_paths, resolved);
    }
    let metadata_ancestors = collect_metadata_ancestors(&denied_paths, &allowed_paths);
    let allow_keychain = matches!(
        config.network_policy,
        AgyPmNetworkPolicy::AgyModelApiAndLoopback {
            allow_keychain_auth: true,
            ..
        }
    );

    let mut out = String::new();
    out.push_str("(version 1)\n");
    out.push_str("(deny default)\n");
    out.push_str("(allow process-exec)\n");
    if !allow_keychain {
        out.push_str("(deny process-exec (literal \"/usr/bin/security\"))\n");
    }
    out.push_str("(allow process-fork)\n");
    out.push_str("(allow process-info* (target same-sandbox))\n");
    out.push_str("(allow signal (target same-sandbox))\n");
    out.push_str("(allow sysctl-read)\n");
    out.push_str("(allow mach-lookup\n");
    for service in BASE_ALLOWED_MACH_LOOKUP_SERVICES {
        out.push_str(&format!("  (global-name \"{service}\")\n"));
    }
    if allow_keychain {
        for service in KEYCHAIN_MACH_LOOKUP_SERVICES {
            out.push_str(&format!("  (global-name \"{service}\")\n"));
        }
    }
    out.push_str(")\n");
    out.push_str("(allow file-read*)\n");
    if !denied_paths.is_empty() {
        out.push_str("(deny file-read*\n");
        for denied in &denied_paths {
            let raw = denied
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "denied_read_paths",
                    detail: "validated path is not UTF-8".to_string(),
                })?;
            let escaped = escape_seatbelt_string(raw, "denied_read_paths")?;
            out.push_str(&format!("  (subpath \"{escaped}\")\n"));
        }
        out.push_str(")\n");
    }
    #[cfg(target_os = "macos")]
    if let Ok(root) = sandbox_catalog_root()
        && denied_paths.contains(&root)
        && allowed_paths.iter().any(|p| is_sandbox_catalog(p, &root))
    {
        let raw = root
            .to_str()
            .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                field: "skill_catalog",
                detail: "invalid temp path".to_string(),
            })?;
        let escaped = escape_seatbelt_string(raw, "skill_catalog")?;
        out.push_str(&format!("(allow file-read-data (literal \"{escaped}\"))\n"));
    }
    if !metadata_ancestors.is_empty() {
        out.push_str("(allow file-read-metadata\n");
        for ancestor in &metadata_ancestors {
            let raw = ancestor
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "allowed_read_subpaths",
                    detail: "validated metadata ancestor is not UTF-8".to_string(),
                })?;
            let escaped = escape_seatbelt_string(raw, "allowed_read_subpaths")?;
            out.push_str(&format!("  (literal \"{escaped}\")\n"));
        }
        out.push_str(")\n");
    }
    if !allowed_paths.is_empty() {
        out.push_str("(allow file-read*\n");
        for allowed in &allowed_paths {
            let raw = allowed
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "allowed_read_subpaths",
                    detail: "validated allowed path is not UTF-8".to_string(),
                })?;
            let escaped = escape_seatbelt_string(raw, "allowed_read_subpaths")?;
            out.push_str(&format!("  (subpath \"{escaped}\")\n"));
        }
        out.push_str(")\n");
    }
    if let Some(workspace) = &config.workspace_root {
        let root = normalize_lexical_absolute(workspace, "workspace_root")?;
        let root = canonicalize_with_dangling_tail(&root, "workspace_root")?;
        for ancestor in root.ancestors().filter(|path| path.parent().is_some()) {
            let skills = ancestor.join(".agents/skills");
            let raw = skills
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "workspace_root",
                    detail: "workspace skill path is not UTF-8".to_string(),
                })?;
            let escaped = escape_seatbelt_string(raw, "workspace_root")?;
            out.push_str(&format!("(deny file-read* (subpath \"{escaped}\"))\n"));
        }
    }
    let leader_raw = canon_leader_tmp
        .to_str()
        .ok_or_else(|| AgyPmSandboxError::InvalidPath {
            field: "leader_tmp_dir",
            detail: "validated path is not UTF-8".to_string(),
        })?;
    let leader_str = escape_seatbelt_string(leader_raw, "leader_tmp_dir")?;
    let private_write_str = writable_private_state_dir
        .map(|dir| {
            let resolved = validate_leader_tmp_dir(dir, config.workspace_root.as_deref())?;
            let raw = resolved
                .to_str()
                .ok_or_else(|| AgyPmSandboxError::InvalidPath {
                    field: "private_state_dir",
                    detail: "validated path is not UTF-8".to_string(),
                })?;
            escape_seatbelt_string(raw, "private_state_dir")
        })
        .transpose()?;
    out.push_str("(allow file-write*\n");
    out.push_str(&format!("  (subpath \"{leader_str}\")\n"));
    if let Some(private_str) = private_write_str {
        out.push_str(&format!("  (subpath \"{private_str}\")\n"));
    }
    out.push_str("  (literal \"/dev/null\")\n");
    out.push_str("  (literal \"/dev/tty\")\n");
    out.push_str("  (literal \"/dev/urandom\")\n");
    out.push_str(")\n");
    out.push_str("(allow network-bind (local ip \"localhost:*\"))\n");
    out.push_str("(allow network-inbound (local ip \"localhost:*\"))\n");
    let mut denied_ports: Vec<u16> = config
        .denied_loopback_ports
        .iter()
        .copied()
        .filter(|port| *port != 0)
        .collect();
    denied_ports.sort_unstable();
    denied_ports.dedup();
    match &config.network_policy {
        AgyPmNetworkPolicy::StrictLoopbackOnly {
            allowed_loopback_ports,
        } => {
            emit_allowed_loopback_ports(&mut out, allowed_loopback_ports, &denied_ports);
        }
        AgyPmNetworkPolicy::AgyModelApiAndLoopback {
            allowed_loopback_ports,
            ..
        } => {
            emit_allowed_loopback_ports(&mut out, allowed_loopback_ports, &denied_ports);
            out.push_str("(allow network-outbound (remote tcp \"*:443\"))\n");
            if !allowed_loopback_ports.contains(&443) || denied_ports.contains(&443) {
                out.push_str("(deny network-outbound (remote ip \"localhost:443\"))\n");
            }
            out.push_str("(allow network-outbound (remote udp \"*:53\"))\n");
            out.push_str(
                "(allow network-outbound (remote unix-socket (path-literal \"/var/run/mDNSResponder\")))\n",
            );
            out.push_str(
                "(allow network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))\n",
            );
            #[cfg(target_os = "macos")]
            if let Some(sock_path) = allowed_unix_socket {
                let escaped = validate_allowed_unix_socket_path(sock_path)?;
                out.push_str(&format!(
                    "(allow network-outbound (remote unix-socket (path-literal \"{escaped}\")))\n"
                ));
            }
            #[cfg(not(target_os = "macos"))]
            if allowed_unix_socket.is_some() {
                return Err(AgyPmSandboxError::InvalidPath {
                    field: "allowed_unix_socket",
                    detail: "unix socket allowlist is unsupported on this platform".to_string(),
                });
            }
        }
    }
    for port in denied_ports {
        out.push_str(&format!(
            "(deny network-outbound (remote ip \"localhost:{port}\"))\n"
        ));
    }
    Ok((out, canon_leader_tmp))
}

#[cfg(target_os = "macos")]
pub(crate) fn sandbox_catalog_root() -> std::io::Result<PathBuf> {
    Ok(fs::canonicalize(std::env::temp_dir())?.join("af-private-skill-catalogs"))
}

#[cfg(target_os = "macos")]
const SKILL_CATALOG_MANIFEST_MAX_BYTES: u64 = 1024 * 1024;
#[cfg(target_os = "macos")]
const ZERO_SKILL_HOST_KEY: &str = "00000000000000000000000000000000";
#[cfg(target_os = "macos")]
const ZERO_SKILL_SNAPSHOT_SHA256: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

#[cfg(target_os = "macos")]
fn is_valid_skill_host_key(key: &str) -> bool {
    af_skill_bundle::lock::is_lower_hex(key, 32) && key != ZERO_SKILL_HOST_KEY
}

#[cfg(target_os = "macos")]
fn is_valid_skill_snapshot_sha256(digest: &str) -> bool {
    af_skill_bundle::lock::is_lower_hex(digest, 64) && digest != ZERO_SKILL_SNAPSHOT_SHA256
}

#[cfg(target_os = "macos")]
fn parse_single_pin_manifest_arg(skill_mcp_args: &[String]) -> Option<&Path> {
    if skill_mcp_args.len() < 3 || skill_mcp_args[0] != "skill" || skill_mcp_args[1] != "mcp" {
        return None;
    }
    let mut found: Option<&Path> = None;
    let mut idx = 2;
    while idx < skill_mcp_args.len() {
        let arg = skill_mcp_args[idx].as_str();
        let value = if arg == "--pin-manifest" {
            idx += 1;
            skill_mcp_args.get(idx).map(String::as_str)?
        } else if let Some(val) = arg.strip_prefix("--pin-manifest=") {
            val
        } else {
            return None;
        };
        if found.is_some() || value.is_empty() {
            return None;
        }
        found = Some(Path::new(value));
        idx += 1;
    }
    found
}

#[cfg(target_os = "macos")]
fn verify_private_dir_meta(
    path: &Path,
    expected_uid: Option<u32>,
    require_rwx: bool,
) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() || (meta.mode() & 0o077) != 0 {
        return None;
    }
    if require_rwx && (meta.mode() & 0o700) != 0o700 {
        return None;
    }
    if expected_uid.is_some_and(|uid| meta.uid() != uid) {
        return None;
    }
    Some(meta.uid())
}

#[cfg(target_os = "macos")]
fn verify_skill_socket_path(sock_path: &Path, expected_uid: Option<u32>) -> Option<PathBuf> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if sock_path.file_name() != Some(OsStr::new("rpc")) {
        return None;
    }
    let sock_dir = sock_path.parent()?;
    let tmp_root = fs::canonicalize("/tmp").ok()?;
    let tmp_meta = fs::symlink_metadata(&tmp_root).ok()?;
    if tmp_meta.file_type().is_symlink()
        || !tmp_meta.is_dir()
        || (((tmp_meta.mode() & 0o002) != 0) && ((tmp_meta.mode() & 0o1000) == 0))
    {
        return None;
    }
    if sock_dir.parent() != Some(tmp_root.as_path()) {
        return None;
    }
    let dir_name = sock_dir.file_name().and_then(OsStr::to_str)?;
    let host_key = dir_name.strip_prefix("afskill-")?;
    if !is_valid_skill_host_key(host_key) {
        return None;
    }
    let dir_uid = verify_private_dir_meta(sock_dir, expected_uid, true)?;
    let sock_meta = fs::symlink_metadata(sock_path).ok()?;
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || sock_meta.uid() != dir_uid
        || (sock_meta.mode() & 0o077) != 0
        || (sock_meta.mode() & 0o600) != 0o600
    {
        return None;
    }
    let raw = sock_path.to_str()?;
    validate_seatbelt_string(raw, "allowed_unix_socket").ok()?;
    Some(sock_path.to_path_buf())
}

#[cfg(target_os = "macos")]
fn validate_allowed_unix_socket_path(path: &Path) -> Result<String, AgyPmSandboxError> {
    let normalized = normalize_lexical_absolute(path, "allowed_unix_socket")?;
    let verified = verify_skill_socket_path(&normalized, None).ok_or_else(|| {
        AgyPmSandboxError::InvalidPath {
            field: "allowed_unix_socket",
            detail: format!(
                "path is not a verified host skill catalog socket: {}",
                normalized.display()
            ),
        }
    })?;
    let raw = verified
        .to_str()
        .ok_or_else(|| AgyPmSandboxError::InvalidPath {
            field: "allowed_unix_socket",
            detail: "path must be valid UTF-8".to_string(),
        })?;
    escape_seatbelt_string(raw, "allowed_unix_socket")
}

#[cfg(target_os = "macos")]
fn resolve_verified_skill_catalog_socket(
    turn_inputs: Option<&AgyPmSandboxTurnInputs>,
    leader_tmp_dir: &Path,
) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let inputs = turn_inputs?;
    if !inputs.allow_skill_catalog_unix_socket {
        return None;
    }
    let raw_manifest = parse_single_pin_manifest_arg(&inputs.skill_mcp_args)?;
    let expected_uid = verify_private_dir_meta(leader_tmp_dir, None, true)?;
    let catalog_root = sandbox_catalog_root().ok()?;
    let temp_parent = catalog_root.parent()?;
    verify_private_dir_meta(temp_parent, Some(expected_uid), false)?;
    verify_private_dir_meta(&catalog_root, Some(expected_uid), false)?;
    let normalized = normalize_lexical_absolute(raw_manifest, "skill_catalog").ok()?;
    if normalized.file_name() != Some(OsStr::new("pin-manifest.json")) {
        return None;
    }
    let parent = normalized.parent()?;
    let resolved_parent = resolve_checked_path(parent, "skill_catalog", true, true).ok()?;
    if !is_sandbox_catalog(&resolved_parent, &catalog_root) {
        return None;
    }
    verify_private_dir_meta(&resolved_parent, Some(expected_uid), true)?;
    let manifest_path = resolved_parent.join("pin-manifest.json");
    let manifest_lstat = fs::symlink_metadata(&manifest_path).ok()?;
    if manifest_lstat.file_type().is_symlink()
        || !manifest_lstat.is_file()
        || manifest_lstat.uid() != expected_uid
        || (manifest_lstat.mode() & 0o077) != 0
    {
        return None;
    }
    let (file, opened_meta) =
        af_skill_bundle::fs_no_follow::open_regular_no_follow(&manifest_path).ok()?;
    if !opened_meta.is_file()
        || opened_meta.dev() != manifest_lstat.dev()
        || opened_meta.ino() != manifest_lstat.ino()
        || opened_meta.uid() != expected_uid
        || (opened_meta.mode() & 0o077) != 0
    {
        return None;
    }
    let bytes = af_skill_bundle::fs_no_follow::read_bounded(
        file,
        SKILL_CATALOG_MANIFEST_MAX_BYTES,
        &manifest_path,
    )
    .ok()?;
    let parsed: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let obj = parsed.as_object()?;
    if obj.get("schema").and_then(serde_json::Value::as_u64)
        != Some(crate::skill_mcp::SKILL_MCP_PIN_MANIFEST_SCHEMA_V3)
    {
        return None;
    }
    let snapshot_sha256 = obj
        .get("snapshot_sha256")
        .and_then(serde_json::Value::as_str)?;
    if !is_valid_skill_snapshot_sha256(snapshot_sha256) {
        return None;
    }
    let host_key = obj.get("host_key").and_then(serde_json::Value::as_str)?;
    if !is_valid_skill_host_key(host_key) {
        return None;
    }
    let tmp_root = fs::canonicalize("/tmp").ok()?;
    let sock_path = tmp_root.join(format!("afskill-{host_key}")).join("rpc");
    verify_skill_socket_path(&sock_path, Some(expected_uid))
}

#[cfg(not(target_os = "macos"))]
fn resolve_verified_skill_catalog_socket(
    _turn_inputs: Option<&AgyPmSandboxTurnInputs>,
    _leader_tmp_dir: &Path,
) -> Option<PathBuf> {
    None
}

#[cfg(any(test, feature = "test-support"))]
pub fn build_seatbelt_profile(config: &AgyPmSandboxConfig) -> Result<String, AgyPmSandboxError> {
    build_seatbelt_profile_with_leader(config).map(|(profile, _)| profile)
}

fn emit_allowed_loopback_ports(out: &mut String, allowed: &[u16], denied: &[u16]) {
    let mut ports: Vec<u16> = allowed
        .iter()
        .copied()
        .filter(|port| *port != 0 && !denied.contains(port))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    for port in ports {
        out.push_str(&format!(
            "(allow network-outbound (remote tcp \"localhost:{port}\"))\n"
        ));
    }
}

pub fn extract_loopback_http_port(raw_url: &str) -> Option<u16> {
    let trimmed = raw_url.trim();
    let after_scheme = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        &trimmed[7..]
    } else if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://") {
        &trimmed[8..]
    } else {
        return None;
    };
    let authority = after_scheme.split(['/', '?', '#']).next().map(str::trim)?;
    let (host, port_str) = if let Some(rest) = authority.strip_prefix('[') {
        let end_bracket = rest.find(']')?;
        let host = &rest[..end_bracket];
        let port_part = rest[end_bracket + 1..].strip_prefix(':')?;
        (host, port_part)
    } else {
        authority.rsplit_once(':')?
    };
    let is_loopback =
        host == "127.0.0.1" || host == "::1" || host.eq_ignore_ascii_case("localhost");
    if !is_loopback {
        return None;
    }
    port_str.parse::<u16>().ok().filter(|port| *port != 0)
}

fn legacy_desk_prefix() -> Option<String> {
    let prefix = crate::config::CODEDEN_HOME_ENV_VAR
        .split('_')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(prefix.to_ascii_lowercase())
}

#[cfg(target_os = "macos")]
fn is_sandbox_catalog(dir: &Path, root: &Path) -> bool {
    dir.parent() == Some(root)
        && dir
            .file_name()
            .and_then(OsStr::to_str)
            .and_then(|s| s.strip_prefix("af-skill-mcp-"))
            .is_some_and(|s| Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s))
}

fn extract_skill_mcp_session_dirs(
    skill_mcp_args: &[String],
    skill_mcp_config_path: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut args = skill_mcp_args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(flag, value)| (flag, Some(value)));
        if !matches!(flag, "--pin-manifest" | "--manifest") {
            continue;
        }
        let manifest_path = value.or_else(|| args.next()).map(Path::new);
        if let Some(path) = manifest_path
            && let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            push_unique_path(&mut dirs, parent.to_path_buf());
        }
    }
    if let Some(config_path) = skill_mcp_config_path
        && let Some(parent) = config_path.parent()
        && !parent.as_os_str().is_empty()
    {
        push_unique_path(&mut dirs, parent.to_path_buf());
    }
    dirs
}

fn is_direct_child_with_prefix_ci(candidate: &Path, parent_dir: &Path, prefix: &str) -> bool {
    let Some(parent) = candidate.parent() else {
        return false;
    };
    if !path_eq_ci(parent, parent_dir) {
        return false;
    }
    let prefix_lower = prefix.to_ascii_lowercase();
    candidate
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            lower.starts_with(&prefix_lower) && lower.len() > prefix_lower.len()
        })
}

fn is_direct_profile_leaf_ci(candidate: &Path, desk_dir: &Path) -> bool {
    let profiles_dir = desk_dir.join("profiles");
    let Some(parent) = candidate.parent() else {
        return false;
    };
    path_eq_ci(parent, &profiles_dir)
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| !name.is_empty())
}

fn is_private_chat_state_dir_ci(candidate: &Path, desk_dir: &Path) -> bool {
    let review_root = desk_dir.join(crate::agy_account::REVIEW_HOME_DIR);
    let chats_dir = review_root.join(crate::agy_account::PRIVATE_CHAT_DIRS_SUBDIR);
    let Some(parent) = candidate.parent() else {
        return false;
    };
    let is_chat_dir = path_eq_ci(parent, &chats_dir)
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(crate::agy_account::is_valid_private_chat_gemini_dir_name);
    if is_chat_dir {
        return true;
    }
    let team_turns_dir = review_root.join(crate::agy_account::PRIVATE_TEAM_TURN_DIRS_SUBDIR);
    let Some(session_dir) = parent.parent() else {
        return false;
    };
    path_eq_ci(session_dir, &team_turns_dir)
        && parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(crate::agy_account::is_valid_private_chat_gemini_dir_name)
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(crate::agy_account::is_valid_private_team_turn_gemini_dir_name)
}

fn is_scoped_attachment_leaf_ci(candidate: &Path, desk_dir: &Path) -> bool {
    let attachments_root = desk_dir.join("chat-attachments");
    let Some(rel) = strip_prefix_ci_components(candidate, &attachments_root) else {
        return false;
    };
    match rel.first().map(String::as_str) {
        Some("sessions" | "sessions-v2") => rel.len() >= 2 && !rel[1].is_empty(),
        Some("rooms") => rel.len() >= 2 && !rel[1].is_empty(),
        Some("bots") => rel.len() >= 3 && !rel[1].is_empty() && !rel[2].is_empty(),
        _ => false,
    }
}

fn is_scoped_secret_request_files_dir_ci(candidate: &Path, desk_dir: &Path) -> bool {
    path_starts_with_ci(candidate, &desk_dir.join("secret-request-files"))
}

fn is_allowed_desk_readable_dir_ci(
    candidate: &Path,
    desk_dir: &Path,
    staged_skills_dir_name: Option<&str>,
) -> bool {
    let in_staged_skills = staged_skills_dir_name
        .filter(|name| !name.is_empty())
        .is_some_and(|name| path_starts_with_ci(candidate, &desk_dir.join(name)));
    in_staged_skills
        || is_scoped_attachment_leaf_ci(candidate, desk_dir)
        || is_scoped_secret_request_files_dir_ci(candidate, desk_dir)
}

fn is_allowlisted_workspace_under_desk_dir_ci(candidate: &Path, desk_dir: &Path) -> bool {
    let Some(rel) = strip_prefix_ci_components(candidate, desk_dir) else {
        return false;
    };
    rel.len() >= 2 && rel[0] == "clones" && !rel[1].is_empty()
}

fn push_checked_allowed_subpath(
    out: &mut Vec<PathBuf>,
    candidate: &Path,
    denied_paths: &[PathBuf],
) {
    let Some(resolved) = resolve_default_allowed_read_subpath(candidate) else {
        return;
    };
    let strictly_inside_denied = denied_paths
        .iter()
        .any(|denied| path_starts_with_ci(&resolved, denied) && !path_eq_ci(&resolved, denied));
    if !strictly_inside_denied {
        return;
    }
    if denied_paths
        .iter()
        .any(|denied| path_starts_with_ci(denied, &resolved))
    {
        return;
    }
    push_unique_path(out, resolved);
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|dir| dir.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn collect_attachment_parent_dirs(attachments: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for att_path in attachments {
        if let Some(parent) = att_path.parent()
            && !parent.as_os_str().is_empty()
        {
            push_unique_path(&mut dirs, parent.to_path_buf());
        }
    }
    dirs
}

fn collapse_lexical_dots(abs_path: &Path) -> PathBuf {
    let mut collapsed = PathBuf::new();
    for component in abs_path.components() {
        match component {
            Component::Prefix(p) => collapsed.push(p.as_os_str()),
            Component::RootDir => collapsed.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if collapsed.parent().is_some() {
                    collapsed.pop();
                }
            }
            Component::Normal(part) => collapsed.push(part),
        }
    }
    collapsed
}

fn collect_symlink_chain_targets(
    raw_path: &Path,
    max_hops: usize,
) -> Result<Vec<PathBuf>, AgyPmSandboxError> {
    let abs = absolute_path(raw_path);
    let mut current = normalize_lexical_absolute(&abs, "denied_read_paths")?;
    let mut targets: Vec<PathBuf> = Vec::new();
    for _ in 0..max_hops {
        let mut prefix = PathBuf::new();
        let mut components = current.components();
        let mut next_hop: Option<PathBuf> = None;
        while let Some(component) = components.next() {
            match component {
                Component::Prefix(p) => prefix.push(p.as_os_str()),
                Component::RootDir => prefix.push(Component::RootDir.as_os_str()),
                Component::CurDir | Component::ParentDir => continue,
                Component::Normal(part) => {
                    prefix.push(part);
                    if is_macos_system_root_symlink(&prefix) {
                        continue;
                    }
                    match fs::symlink_metadata(&prefix) {
                        Ok(meta) if meta.file_type().is_symlink() => {
                            let link_target = fs::read_link(&prefix).map_err(|err| {
                                AgyPmSandboxError::InvalidPath {
                                    field: "denied_read_paths",
                                    detail: format!(
                                        "failed to inspect symlink ({}): {err}",
                                        prefix.display()
                                    ),
                                }
                            })?;
                            let mut combined = if link_target.is_absolute() {
                                link_target
                            } else {
                                prefix
                                    .parent()
                                    .map(|parent| parent.join(&link_target))
                                    .unwrap_or(link_target)
                            };
                            for rest in components {
                                match rest {
                                    Component::Normal(seg) => combined.push(seg),
                                    Component::ParentDir => combined.push(".."),
                                    Component::CurDir
                                    | Component::Prefix(_)
                                    | Component::RootDir => {}
                                }
                            }
                            let collapsed = collapse_lexical_dots(&absolute_path(&combined));
                            let normalized =
                                normalize_lexical_absolute(&collapsed, "denied_read_paths")?;
                            next_hop = Some(normalized);
                            break;
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
        }
        let Some(hop) = next_hop else {
            break;
        };
        if targets.iter().any(|existing| path_eq_ci(existing, &hop)) {
            break;
        }
        push_unique_path(&mut targets, hop.clone());
        current = hop;
    }
    Ok(targets)
}

fn push_denied_path_with_symlink_targets(
    out: &mut Vec<PathBuf>,
    raw_path: &Path,
) -> Result<(), AgyPmSandboxError> {
    let primary = validate_denied_read_path(raw_path, false)?;
    push_unique_path(out, primary);
    for target in collect_symlink_chain_targets(raw_path, 8)? {
        if target.parent().is_none() {
            continue;
        }
        let resolved = validate_denied_read_path(&target, false)?;
        push_unique_path(out, resolved);
    }
    Ok(())
}

pub fn collect_default_read_policy_for(
    cwd: &Path,
    turn_inputs: Option<&AgyPmSandboxTurnInputs>,
    host: Option<&AgyPmSandboxHostContext>,
    env_entries: &[(String, String)],
    command_agy_home: Option<&Path>,
    force_file_token_storage: bool,
    denied_home_dirs: &[&str],
) -> Result<DefaultAgyReadPolicy, AgyPmSandboxError> {
    let data_dir_env_keys: [&str; 8] = [
        crate::config::DATA_DIR_ENV_VAR,
        crate::config::AFDESK_HOME_ENV_VAR,
        crate::config::LOCK_HOME_ENV_VAR,
        crate::config::LEGACY_HOME_ENV_VAR,
        crate::config::CODEDEN_HOME_ENV_VAR,
        "AGENTFLOW_DATA_DIR",
        "AF_DESK_DATA_DIR",
        "AF_DATA_DIR",
    ];
    let abs_cwd = absolute_path(cwd);
    let mut denied_read_paths = Vec::new();
    #[cfg(target_os = "macos")]
    let catalog_root = sandbox_catalog_root().map_err(|e| AgyPmSandboxError::InvalidPath {
        field: "skill_catalog",
        detail: e.to_string(),
    })?;
    #[cfg(target_os = "macos")]
    push_unique_path(
        &mut denied_read_paths,
        validate_denied_read_path(&catalog_root, true)?,
    );
    let mut resolved_desk_dirs: Vec<PathBuf> = Vec::new();
    let mut home_dirs: Vec<PathBuf> = Vec::new();

    if let Some(host_ctx) = host {
        if let Some(dir) = host_ctx.data_dir.as_deref() {
            let resolved = validate_denied_read_path(dir, false)?;
            push_unique_path(&mut resolved_desk_dirs, resolved);
        }
        if let Some(dir) = host_ctx.lock_home.as_deref() {
            let resolved = validate_denied_read_path(dir, false)?;
            push_unique_path(&mut resolved_desk_dirs, resolved);
        }
        if let Some(tok_file) = host_ctx.token_file.as_deref() {
            let abs_tok = absolute_path(tok_file);
            let resolved = validate_denied_read_path(&abs_tok, false)?;
            push_unique_path(&mut denied_read_paths, resolved);
        }
    }

    for (key, value) in env_entries {
        if value.trim().is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("HOME") {
            let p = PathBuf::from(value);
            if !home_dirs.iter().any(|existing| path_eq_ci(existing, &p)) {
                home_dirs.push(p);
            }
            continue;
        }
        if data_dir_env_keys
            .iter()
            .any(|wanted| wanted.eq_ignore_ascii_case(key))
        {
            let resolved = validate_denied_read_path(Path::new(value), false)?;
            push_unique_path(&mut resolved_desk_dirs, resolved);
        }
    }

    if home_dirs.is_empty() {
        return Err(AgyPmSandboxError::InvalidPath {
            field: "HOME",
            detail: "HOME environment variable is required to derive user credential deny paths"
                .to_string(),
        });
    }

    let legacy_prefix = legacy_desk_prefix();
    for home in &home_dirs {
        let default_desk = validate_denied_read_path(&home.join(".agentflow-desk"), false)?;
        push_unique_path(&mut resolved_desk_dirs, default_desk);
        if let Some(prefix) = legacy_prefix.as_deref() {
            let legacy_dir = validate_denied_read_path(&home.join(format!(".{prefix}")), false)?;
            push_unique_path(&mut resolved_desk_dirs, legacy_dir);
        }
    }

    for desk_dir in &resolved_desk_dirs {
        push_unique_path(&mut denied_read_paths, desk_dir.clone());
    }

    let allow_keychain_auth = !force_file_token_storage;
    for home in &home_dirs {
        for subpath in HOME_SENSITIVE_CREDENTIAL_SUBPATHS
            .iter()
            .chain(denied_home_dirs)
        {
            push_denied_path_with_symlink_targets(&mut denied_read_paths, &home.join(subpath))?;
        }
        if !allow_keychain_auth {
            push_denied_path_with_symlink_targets(
                &mut denied_read_paths,
                &home.join("Library/Keychains"),
            )?;
        }
    }

    let mut allowed_read_subpaths = Vec::new();

    let staged_skills_dir_name = turn_inputs
        .and_then(|inputs| inputs.staged_skills_dir_name.as_deref())
        .filter(|name| !name.is_empty());

    if let Some(skills_dir_name) = staged_skills_dir_name {
        for desk_dir in &resolved_desk_dirs {
            let skills_readonly = desk_dir.join(skills_dir_name);
            push_checked_allowed_subpath(
                &mut allowed_read_subpaths,
                &skills_readonly,
                &denied_read_paths,
            );
        }
    }

    if let Some(inputs) = turn_inputs {
        let mut readable_candidates = collect_attachment_parent_dirs(&inputs.attachment_paths);
        for extra in &inputs.extra_readable_dirs {
            if !extra.as_os_str().is_empty() {
                push_unique_path(&mut readable_candidates, extra.clone());
            }
        }
        for candidate in &readable_candidates {
            if let Some(resolved) = resolve_default_allowed_read_subpath(candidate)
                && resolved_desk_dirs.iter().any(|desk_dir| {
                    is_allowed_desk_readable_dir_ci(&resolved, desk_dir, staged_skills_dir_name)
                })
            {
                push_checked_allowed_subpath(
                    &mut allowed_read_subpaths,
                    &resolved,
                    &denied_read_paths,
                );
            }
        }
        for candidate in extract_skill_mcp_session_dirs(
            &inputs.skill_mcp_args,
            inputs.skill_mcp_config_path.as_deref(),
        ) {
            #[cfg(target_os = "macos")]
            if let Some(resolved) = resolve_default_allowed_read_subpath(&candidate)
                && is_sandbox_catalog(&resolved, &catalog_root)
            {
                push_checked_allowed_subpath(
                    &mut allowed_read_subpaths,
                    &resolved,
                    &denied_read_paths,
                );
                continue;
            }
            if let Some(resolved) = resolve_default_allowed_read_subpath(&candidate)
                && resolved_desk_dirs.iter().any(|desk_dir| {
                    is_direct_child_with_prefix_ci(
                        &resolved,
                        &desk_dir.join("tmp"),
                        "af-skill-mcp-",
                    )
                })
            {
                push_checked_allowed_subpath(
                    &mut allowed_read_subpaths,
                    &resolved,
                    &denied_read_paths,
                );
            }
        }
    }

    if let Some(agy_home) = command_agy_home
        && let Some(resolved) = resolve_default_allowed_read_subpath(agy_home)
        && resolved_desk_dirs
            .iter()
            .any(|desk_dir| is_direct_profile_leaf_ci(&resolved, desk_dir))
    {
        let resolved = if force_file_token_storage {
            crate::agy_account::isolated_acp_home(&resolved)
        } else {
            Some(resolved)
        };
        if let Some(allowed) = resolved {
            push_checked_allowed_subpath(&mut allowed_read_subpaths, &allowed, &denied_read_paths);
        }
    }

    if let Some(private_dir) = turn_inputs.and_then(|inputs| inputs.private_state_dir.as_deref())
        && let Some(resolved) = resolve_default_allowed_read_subpath(private_dir)
        && resolved_desk_dirs
            .iter()
            .any(|desk_dir| is_private_chat_state_dir_ci(&resolved, desk_dir))
    {
        push_checked_allowed_subpath(&mut allowed_read_subpaths, &resolved, &denied_read_paths);
    }

    if let Some(resolved_cwd) = resolve_default_allowed_read_subpath(&abs_cwd)
        && resolved_desk_dirs
            .iter()
            .any(|desk_dir| is_allowlisted_workspace_under_desk_dir_ci(&resolved_cwd, desk_dir))
    {
        push_checked_allowed_subpath(
            &mut allowed_read_subpaths,
            &resolved_cwd,
            &denied_read_paths,
        );
    }

    Ok(DefaultAgyReadPolicy {
        denied_read_paths,
        allowed_read_subpaths,
        allow_keychain_auth,
    })
}

fn collect_default_read_policy(
    cwd: &Path,
    turn_inputs: Option<&AgyPmSandboxTurnInputs>,
    host: Option<&AgyPmSandboxHostContext>,
    command: &Command,
) -> Result<DefaultAgyReadPolicy, AgyPmSandboxError> {
    let denied_home_dirs = turn_inputs
        .map(|inputs| inputs.denied_home_dirs.as_slice())
        .filter(|dirs| !dirs.is_empty())
        .ok_or_else(|| AgyPmSandboxError::InvalidPath {
            field: "denied_home_dirs",
            detail: "settings directories of other providers are required".to_string(),
        })?;
    let mut env_entries: Vec<(String, String)> = Vec::new();
    let mut command_agy_home: Option<PathBuf> = None;
    let mut force_file_token_storage = false;
    for (key, value) in command.as_std().get_envs() {
        if let (Some(k), Some(v)) = (key.to_str(), value.and_then(|val| val.to_str())) {
            if k == "AGY_HOME" && !v.trim().is_empty() {
                command_agy_home = Some(PathBuf::from(v));
            }
            if k == crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV && v.trim() == "1" {
                force_file_token_storage = true;
            }
            env_entries.push((k.to_string(), v.to_string()));
        }
    }
    for (key, value) in std::env::vars_os() {
        if let (Some(k), Some(v)) = (key.to_str(), value.to_str()) {
            env_entries.push((k.to_string(), v.to_string()));
        }
    }
    collect_default_read_policy_for(
        cwd,
        turn_inputs,
        host,
        &env_entries,
        command_agy_home.as_deref(),
        force_file_token_storage,
        denied_home_dirs,
    )
}

fn effective_allowed_loopback_ports(config: &AgyPmSandboxConfig) -> Vec<u16> {
    let raw = match &config.network_policy {
        AgyPmNetworkPolicy::StrictLoopbackOnly {
            allowed_loopback_ports,
        }
        | AgyPmNetworkPolicy::AgyModelApiAndLoopback {
            allowed_loopback_ports,
            ..
        } => allowed_loopback_ports.as_slice(),
    };
    let mut effective: Vec<u16> = raw
        .iter()
        .copied()
        .filter(|port| *port != 0 && !config.denied_loopback_ports.contains(port))
        .collect();
    effective.sort_unstable();
    effective.dedup();
    effective
}

pub fn prepare_agy_pm_sandbox_command(
    command: Command,
    cwd: &Path,
    turn_inputs: Option<&AgyPmSandboxTurnInputs>,
    host: Option<&AgyPmSandboxHostContext>,
    explicit_config: Option<&AgyPmSandboxConfig>,
    support: AgyPmSandboxSupport,
    clear_inherited_env: bool,
) -> Result<(Command, AgyPmSandboxSession), AgyPmSandboxError> {
    require_sandbox_support(support)?;

    if let Some(config) = explicit_config {
        let allowed_loopback_ports = effective_allowed_loopback_ports(config);
        let (wrapped, profile_guard) =
            wrap_tokio_command_with_options(command, config, support, clear_inherited_env)?;
        return Ok((
            wrapped,
            AgyPmSandboxSession {
                _profile_guard: profile_guard,
                leader_tmp_guard: None,
                allowed_loopback_ports,
            },
        ));
    }

    let leader_guard = SandboxLeaderTmpGuard::create()?;
    let read_policy = collect_default_read_policy(cwd, turn_inputs, host, &command)?;
    let mut denied_loopback_ports = Vec::new();
    if let Some(host_ctx) = host {
        if let Some(port) = host_ctx.desk_port.filter(|p| *p != 0) {
            denied_loopback_ports.push(port);
        }
        if let Some(port) = host_ctx.attach_port.filter(|p| *p != 0)
            && !denied_loopback_ports.contains(&port)
        {
            denied_loopback_ports.push(port);
        }
    }
    let allowed_loopback_ports: Vec<u16> = turn_inputs
        .map(|inputs| inputs.allowed_loopback_ports.as_slice())
        .unwrap_or_default()
        .iter()
        .copied()
        .filter(|port| *port != 0 && !denied_loopback_ports.contains(port))
        .collect();
    let config = AgyPmSandboxConfig {
        leader_tmp_dir: leader_guard.path().to_path_buf(),
        workspace_root: Some(absolute_path(cwd)),
        denied_read_paths: read_policy.denied_read_paths,
        allowed_read_subpaths: read_policy.allowed_read_subpaths,
        denied_loopback_ports,
        network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
            allowed_loopback_ports,
            allow_keychain_auth: read_policy.allow_keychain_auth,
        },
    };
    let effective_ports = effective_allowed_loopback_ports(&config);
    let allowed_unix_socket =
        resolve_verified_skill_catalog_socket(turn_inputs, leader_guard.path());
    let writable_private_state_dir = turn_inputs
        .and_then(|inputs| inputs.private_state_dir.as_deref())
        .map(|dir| {
            let resolved = resolve_checked_path(
                &normalize_lexical_absolute(dir, "private_state_dir")?,
                "private_state_dir",
                true,
                true,
            )?;
            let allowed = config
                .allowed_read_subpaths
                .iter()
                .any(|entry| path_eq_ci(entry, &resolved));
            if !allowed {
                return Err(AgyPmSandboxError::InvalidPath {
                    field: "private_state_dir",
                    detail: format!(
                        "private_state_dir ({}) must be a valid chat or team-turn directory under data_dir/{}",
                        resolved.display(),
                        crate::agy_account::REVIEW_HOME_DIR
                    ),
                });
            }
            Ok(resolved)
        })
        .transpose()?;
    let (wrapped, profile_guard) = wrap_tokio_command_with_options_and_socket(
        command,
        &config,
        support,
        clear_inherited_env,
        allowed_unix_socket.as_deref(),
        writable_private_state_dir.as_deref(),
    )?;
    Ok((
        wrapped,
        AgyPmSandboxSession {
            _profile_guard: profile_guard,
            leader_tmp_guard: Some(leader_guard),
            allowed_loopback_ports: effective_ports,
        },
    ))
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

const LEADER_TMP_DIR_PREFIX: &str = "af-agy-pm-tmp-";

#[derive(Debug)]
pub struct SandboxLeaderTmpGuard {
    path: PathBuf,
}

impl SandboxLeaderTmpGuard {
    pub fn create() -> Result<Self, AgyPmSandboxError> {
        let base = std::env::temp_dir();
        let dir = base.join(format!(
            "{LEADER_TMP_DIR_PREFIX}{}-{}",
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

pub fn sweep_stale_leader_tmp_dirs_in(base: &Path, is_pid_alive: impl Fn(u32) -> bool) -> usize {
    let Ok(entries) = fs::read_dir(base) else {
        return 0;
    };
    let self_pid = std::process::id();
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(rest) = name_str.strip_prefix(LEADER_TMP_DIR_PREFIX) else {
            continue;
        };
        let Some((pid_str, uuid_str)) = rest.split_once('-') else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == 0 || pid == self_pid || Uuid::parse_str(uuid_str).is_err() || is_pid_alive(pid) {
            continue;
        }
        if fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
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

fn is_stripped_secret_env_key(key: &OsStr) -> bool {
    let Some(raw) = key.to_str() else {
        return false;
    };
    STRIPPED_DESK_SECRET_ENV_KEYS
        .iter()
        .any(|forbidden| raw.eq_ignore_ascii_case(forbidden))
        || af_vault::is_scrubbed_vault_env_key(raw)
}

#[cfg(any(test, feature = "test-support"))]
pub fn wrap_std_command_with_support(
    program: &OsStr,
    args: &[OsString],
    config: &AgyPmSandboxConfig,
    support: AgyPmSandboxSupport,
) -> Result<(std::process::Command, SandboxProfileGuard), AgyPmSandboxError> {
    require_sandbox_support(support)?;
    let (profile_text, canon_leader_tmp) = build_seatbelt_profile_with_leader(config)?;
    let guard = SandboxProfileGuard::write_profile(&profile_text)?;
    let (wrapper_bin, wrapper_args) = build_sandbox_exec_argv(guard.path(), program, args)?;
    let mut cmd = std::process::Command::new(wrapper_bin);
    cmd.args(wrapper_args);
    for key in STRIPPED_DESK_SECRET_ENV_KEYS {
        cmd.env_remove(key);
    }
    crate::vault::scrub_std_command_env(&mut cmd);
    cmd.env("TMPDIR", canon_leader_tmp);
    Ok((cmd, guard))
}

pub fn wrap_tokio_command_with_options(
    command: Command,
    config: &AgyPmSandboxConfig,
    support: AgyPmSandboxSupport,
    clear_inherited_env: bool,
) -> Result<(Command, SandboxProfileGuard), AgyPmSandboxError> {
    wrap_tokio_command_with_options_and_socket(
        command,
        config,
        support,
        clear_inherited_env,
        None,
        None,
    )
}

fn wrap_tokio_command_with_options_and_socket(
    command: Command,
    config: &AgyPmSandboxConfig,
    support: AgyPmSandboxSupport,
    clear_inherited_env: bool,
    allowed_unix_socket: Option<&Path>,
    writable_private_state_dir: Option<&Path>,
) -> Result<(Command, SandboxProfileGuard), AgyPmSandboxError> {
    require_sandbox_support(support)?;
    let (profile_text, canon_leader_tmp) = build_seatbelt_profile_with_leader_and_socket(
        config,
        allowed_unix_socket,
        writable_private_state_dir,
    )?;
    let std_cmd = command.as_std();
    let program = std_cmd.get_program().to_os_string();
    let args: Vec<OsString> = std_cmd.get_args().map(OsStr::to_os_string).collect();
    let guard = SandboxProfileGuard::write_profile(&profile_text)?;
    let (wrapper_bin, wrapper_args) = build_sandbox_exec_argv(guard.path(), &program, &args)?;

    let mut wrapped = Command::new(wrapper_bin);
    wrapped.args(wrapper_args);
    if let Some(dir) = std_cmd.get_current_dir() {
        wrapped.current_dir(dir);
    }
    if clear_inherited_env {
        wrapped.env_clear();
    }
    for (key, value) in std_cmd.get_envs() {
        if is_stripped_secret_env_key(key) {
            wrapped.env_remove(key);
            continue;
        }
        match value {
            Some(val) => {
                wrapped.env(key, val);
            }
            None => {
                wrapped.env_remove(key);
            }
        }
    }
    for key in STRIPPED_DESK_SECRET_ENV_KEYS {
        wrapped.env_remove(key);
    }
    crate::vault::scrub_child_command_env(&mut wrapped);
    wrapped.env("TMPDIR", canon_leader_tmp);
    Ok((wrapped, guard))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{SupportedProvider, private_home_dirs_of_other_providers};

    fn other_provider_dirs() -> Vec<&'static str> {
        private_home_dirs_of_other_providers(SupportedProvider::Agy).collect()
    }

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
    fn default_policy_refuses_a_turn_without_other_provider_dirs() {
        let temp_root = make_temp_dir("denied-home-dirs");
        let mut command = Command::new("/bin/sh");
        command.env("HOME", &temp_root);
        let missing = AgyPmSandboxTurnInputs::default();
        for inputs in [None, Some(&missing)] {
            let err = collect_default_read_policy(&temp_root, inputs, None, &command)
                .expect_err("missing provider dirs must fail closed");
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
            assert!(err.to_string().contains("denied_home_dirs"), "{err}");
        }
        let given = AgyPmSandboxTurnInputs {
            denied_home_dirs: other_provider_dirs(),
            ..Default::default()
        };
        assert!(collect_default_read_policy(&temp_root, Some(&given), None, &command).is_ok());
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn probe_and_effective_support_fail_closed_across_all_gates() {
        assert_eq!(
            AGY_PM_SANDBOX_UNAVAILABLE_CODE,
            "agy_pm_sandbox_unavailable"
        );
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
    fn build_seatbelt_profile_enforces_narrow_process_mach_keychain_and_desk_port_deny() {
        let root = make_temp_dir("profile");
        let leader = root.join("leader-tmp");
        let repo = root.join("repo");
        let neighbor = root.join("Work (2026); repo");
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
            denied_loopback_ports: vec![45678],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![8443, 0, 8443, 9123],
            },
        };
        let strict = build_seatbelt_profile(&strict_cfg).expect("build strict profile");
        let canon_neighbor = fs::canonicalize(&neighbor).expect("canon neighbor");

        assert!(strict.contains(&format!(
            "(deny file-read* (subpath \"{}/.agents/skills\"))",
            fs::canonicalize(&repo).unwrap().display()
        )));
        assert!(strict.starts_with("(version 1)\n(deny default)\n"));
        assert!(strict.contains("(allow process-exec)\n"));
        assert!(strict.contains("(deny process-exec (literal \"/usr/bin/security\"))\n"));
        assert!(strict.contains("(allow process-info* (target same-sandbox))\n"));
        assert!(strict.contains("(allow signal (target same-sandbox))\n"));
        assert!(!strict.contains("(allow process*)"));
        assert!(!strict.contains("(allow mach*)"));
        assert!(!strict.contains("(allow ipc*)"));
        assert!(!strict.contains("com.apple.nsurlsessiond"));
        assert!(!strict.contains("com.apple.SecurityServer"));
        assert!(!strict.contains("com.apple.securityd.xpc"));
        assert!(strict.contains(&format!("  (subpath \"{}\")\n", canon_neighbor.display())));
        assert!(strict.contains("(deny network-outbound (remote ip \"localhost:45678\"))\n"));

        let api_keychain_off = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: leader.clone(),
            workspace_root: Some(repo.clone()),
            denied_read_paths: vec![],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![39999],
            network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
                allowed_loopback_ports: vec![39999, 41234, 41234],
                allow_keychain_auth: false,
            },
        })
        .expect("api keychain off");
        assert!(!api_keychain_off.contains("com.apple.SecurityServer"));
        assert!(!api_keychain_off.contains("com.apple.nsurlsessiond"));
        assert!(api_keychain_off.contains("(deny process-exec (literal \"/usr/bin/security\"))\n"));
        assert!(
            !api_keychain_off.contains("(allow network-outbound (remote ip \"localhost:*\"))"),
            "must never emit wildcard localhost:* outbound"
        );
        assert!(
            api_keychain_off
                .contains("(allow network-outbound (remote tcp \"localhost:41234\"))\n")
        );
        assert!(
            !api_keychain_off
                .contains("(allow network-outbound (remote tcp \"localhost:39999\"))\n")
        );
        assert!(
            api_keychain_off.contains("(deny network-outbound (remote ip \"localhost:39999\"))\n")
        );

        let api_keychain_on = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: leader,
            workspace_root: Some(repo),
            denied_read_paths: vec![],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![],
            network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
                allowed_loopback_ports: vec![],
                allow_keychain_auth: true,
            },
        })
        .expect("api keychain on");
        assert!(api_keychain_on.contains("com.apple.SecurityServer"));
        assert!(!api_keychain_on.contains("com.apple.nsurlsessiond"));
        assert!(!api_keychain_on.contains("(deny process-exec (literal \"/usr/bin/security\"))"));
        assert!(!api_keychain_on.contains("(allow network-outbound (remote ip \"localhost:*\"))"));

        assert_eq!(
            extract_loopback_http_port("http://127.0.0.1:45678/mcp"),
            Some(45678)
        );
        assert_eq!(
            extract_loopback_http_port("HTTPS://LocalHost:8443/path?x=1"),
            Some(8443)
        );
        assert_eq!(
            extract_loopback_http_port("http://[::1]:9000/mcp"),
            Some(9000)
        );
        assert_eq!(
            extract_loopback_http_port("http://example.com:8080/mcp"),
            None
        );
        assert_eq!(extract_loopback_http_port("http://127.0.0.1:0/mcp"), None);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_validation_rejects_control_chars_traversal_relative_overlap_and_symlinks() {
        let root = make_temp_dir("inject");
        let leader = root.join("leader-tmp");
        let repo = root.join("repo");
        let nested_in_repo = repo.join("sub-tmp");
        fs::create_dir_all(&leader).expect("leader");
        fs::create_dir_all(&nested_in_repo).expect("nested_in_repo");

        for bad in [
            PathBuf::from("relative/path"),
            PathBuf::from("/tmp/a/../b"),
            PathBuf::from("/tmp/bad\nnewline"),
            PathBuf::from("/tmp/bad\rreturn"),
            PathBuf::from("/tmp/bad\0nul"),
            PathBuf::from("/"),
        ] {
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: leader.clone(),
                workspace_root: None,
                denied_read_paths: vec![bad.clone()],
                allowed_read_subpaths: vec![],
                denied_loopback_ports: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err(&format!("must reject denied path {}", bad.display()));
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        let escaped_quote = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: leader.clone(),
            workspace_root: None,
            denied_read_paths: vec![root.join("dir\"quote\\slash(2026);x")],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![],
            },
        })
        .expect("quotes/backslashes/parens must be escaped cleanly");
        assert!(escaped_quote.contains("dir\\\"quote\\\\slash(2026);x"));

        for overlapping in [repo.clone(), nested_in_repo, root.clone()] {
            let err = build_seatbelt_profile(&AgyPmSandboxConfig {
                leader_tmp_dir: overlapping.clone(),
                workspace_root: Some(repo.clone()),
                denied_read_paths: vec![],
                allowed_read_subpaths: vec![],
                denied_loopback_ports: vec![],
                network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                    allowed_loopback_ports: vec![],
                },
            })
            .expect_err("must reject overlapping leader_tmp_dir");
            assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sweep_stale_leader_tmp_dirs_removes_only_dead_pid_real_dirs() {
        let base = make_temp_dir("sweep-leader-tmp");
        let dead_dir = base.join(format!("{LEADER_TMP_DIR_PREFIX}424242-{}", Uuid::new_v4()));
        let alive_dir = base.join(format!("{LEADER_TMP_DIR_PREFIX}424243-{}", Uuid::new_v4()));
        let target_dir = base.join("external-target");
        let link_path = base.join(format!("{LEADER_TMP_DIR_PREFIX}424242-{}", Uuid::new_v4()));
        fs::create_dir_all(&dead_dir).expect("dead dir");
        fs::create_dir_all(&alive_dir).expect("alive dir");
        fs::create_dir_all(&target_dir).expect("target dir");
        std::os::unix::fs::symlink(&target_dir, &link_path).expect("symlink");

        let removed = sweep_stale_leader_tmp_dirs_in(&base, |pid| pid == 424243);
        assert_eq!(removed, 1);
        assert!(!dead_dir.exists(), "dead PID dir must be removed");
        assert!(alive_dir.exists(), "alive PID dir must be kept");
        assert!(link_path.symlink_metadata().is_ok(), "symlink must be kept");
        assert!(target_dir.exists(), "symlink target must be kept");

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    fn create_dangling_link_fixture(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).expect("dangling link fixture");
    }

    #[test]
    fn default_read_policy_uses_host_context_fails_closed_on_bad_deny_and_scopes_attachments() {
        let temp_root = make_temp_dir("policy");
        let data_dir = temp_root.join("Desk (Data)");
        let lock_dir = temp_root.join("desk-lock");
        let token_file = temp_root.join("custom-token");
        let fake_home = temp_root.join("home");
        let clone_ws = data_dir.join("clones/c-1");
        let qa_browser = data_dir.join("qa-browser-profiles/p-1");
        let my_session_att = data_dir.join("chat-attachments/sessions/s-mine");
        let my_session_v2_att = data_dir.join(
            "chat-attachments/sessions-v2/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        );
        let my_bot_att = data_dir.join("chat-attachments/bots/b-1/conv-1");
        let my_skill_mcp = data_dir.join("tmp/af-skill-mcp-xyz");
        let active_profile_dir = data_dir.join("profiles/acc-mine");
        for dir in [
            &data_dir,
            &lock_dir,
            &fake_home,
            &clone_ws,
            &qa_browser,
            &my_session_att,
            &my_session_v2_att,
            &my_bot_att,
            &my_skill_mcp,
            &active_profile_dir,
            &crate::agy_account::isolated_acp_home(&active_profile_dir).unwrap(),
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::write(&token_file, "secret-token").expect("write token");
        let manifest_path = my_skill_mcp.join("pin-manifest.json");
        fs::write(&manifest_path, "{}").expect("manifest");
        let missing_kube_target = Path::new("../missing-kube-target");
        let missing_config_target = temp_root.join("missing-config-dir");
        #[cfg(unix)]
        {
            create_dangling_link_fixture(missing_kube_target, &fake_home.join(".kube"));
            create_dangling_link_fixture(&missing_config_target, &fake_home.join(".config"));
        }

        let turn_inputs = AgyPmSandboxTurnInputs {
            attachment_paths: Vec::new(),
            extra_readable_dirs: vec![
                data_dir.join("chat-attachments"),
                data_dir.join("chat-attachments/sessions"),
                data_dir.join("chat-attachments/sessions-v2"),
                data_dir.join("chat-attachments/bots"),
                data_dir.join("chat-attachments/bots/b-1"),
                data_dir.join("chat-attachments/rooms"),
                my_session_att.clone(),
                my_session_v2_att.clone(),
                my_bot_att.clone(),
            ],
            skill_mcp_args: vec![
                "skill".to_string(),
                "mcp".to_string(),
                "--pin-manifest".to_string(),
                manifest_path.display().to_string(),
            ],
            skill_mcp_config_path: None,
            allow_skill_catalog_unix_socket: false,
            staged_skills_dir_name: Some("skills-readonly".to_string()),
            allowed_loopback_ports: vec![45679],
            denied_home_dirs: other_provider_dirs(),
            private_state_dir: None,
        };

        let host = AgyPmSandboxHostContext {
            data_dir: Some(data_dir.clone()),
            lock_home: Some(lock_dir.clone()),
            token_file: Some(token_file.clone()),
            desk_port: Some(41234),
            attach_port: Some(41235),
        };
        let env_entries = vec![("HOME".to_string(), fake_home.display().to_string())];

        let policy = collect_default_read_policy_for(
            &clone_ws,
            Some(&turn_inputs),
            Some(&host),
            &env_entries,
            Some(&active_profile_dir),
            true,
            &other_provider_dirs(),
        )
        .expect("host-context policy must build cleanly");

        let canon_data = validate_denied_read_path(&data_dir, false).expect("canon data");
        let canon_lock = validate_denied_read_path(&lock_dir, false).expect("canon lock");
        let canon_tok = validate_denied_read_path(&token_file, false).expect("canon tok");
        let canon_home = validate_denied_read_path(&fake_home, false).expect("canon home");

        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_data))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_lock))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_tok))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_home.join(".codex")))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_home.join(".claude")))
        );
        for descriptor in crate::providers::registered_descriptors() {
            let is_other = descriptor.id != SupportedProvider::Agy.descriptor().id;
            for dir in descriptor.private_home_dirs() {
                assert_eq!(
                    policy
                        .denied_read_paths
                        .iter()
                        .any(|p| path_eq_ci(p, &canon_home.join(dir))),
                    is_other,
                    "{dir}"
                );
            }
        }
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_home.join("Library/Keychains")))
        );
        let canon_temp_root =
            validate_denied_read_path(&temp_root, false).expect("canon temp_root");
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_home.join(".kube")))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_temp_root.join("missing-kube-target")))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_home.join(".config/gh")))
        );
        assert!(
            policy
                .denied_read_paths
                .iter()
                .any(|p| path_eq_ci(p, &canon_temp_root.join("missing-config-dir/gh")))
        );
        let profile_leader = make_temp_dir("policy-leader");
        let profile_from_policy = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: profile_leader.clone(),
            workspace_root: Some(clone_ws.clone()),
            denied_read_paths: policy.denied_read_paths.clone(),
            allowed_read_subpaths: policy.allowed_read_subpaths.clone(),
            denied_loopback_ports: vec![41234, 41235],
            network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
                allowed_loopback_ports: vec![45679],
                allow_keychain_auth: policy.allow_keychain_auth,
            },
        })
        .expect("build_seatbelt_profile must accept dangling leaf and ancestor symlinks");
        assert!(
            profile_from_policy.contains("(deny network-outbound (remote ip \"localhost:443\"))")
        );
        let _ = fs::remove_dir_all(&profile_leader);
        assert!(!policy.allow_keychain_auth);

        let canon_att =
            resolve_default_allowed_read_subpath(&my_session_att).expect("canon session att");
        let canon_v2_att =
            resolve_default_allowed_read_subpath(&my_session_v2_att).expect("canon session v2 att");
        let canon_bot_att =
            resolve_default_allowed_read_subpath(&my_bot_att).expect("canon bot att");
        let canon_skill_mcp =
            resolve_default_allowed_read_subpath(&my_skill_mcp).expect("canon skill mcp");
        let canon_profile = resolve_default_allowed_read_subpath(
            &crate::agy_account::isolated_acp_home(&active_profile_dir).unwrap(),
        )
        .expect("canon profile");
        let canon_clone = resolve_default_allowed_read_subpath(&clone_ws).expect("canon clone");
        assert!(
            policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_att))
        );
        assert!(
            policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_v2_att))
        );
        assert!(
            policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_bot_att))
        );
        assert!(
            policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_skill_mcp))
        );
        assert!(
            policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_profile))
        );
        assert!(
            policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_clone))
        );
        for forbidden_container in [
            canon_data.join("chat-attachments"),
            canon_data.join("chat-attachments/sessions"),
            canon_data.join("chat-attachments/sessions-v2"),
            canon_data.join("chat-attachments/bots"),
            canon_data.join("chat-attachments/bots/b-1"),
            canon_data.join("chat-attachments/rooms"),
            canon_data.join("tmp"),
            canon_data.join("profiles"),
        ] {
            assert!(
                !policy
                    .allowed_read_subpaths
                    .iter()
                    .any(|p| path_eq_ci(p, &forbidden_container)),
                "must never allow container {}",
                forbidden_container.display()
            );
        }

        let qa_policy = collect_default_read_policy_for(
            &qa_browser,
            None,
            Some(&host),
            &env_entries,
            None,
            false,
            &other_provider_dirs(),
        )
        .expect("qa_browser cwd builds policy");
        let canon_qa = resolve_default_allowed_read_subpath(&qa_browser).expect("canon qa");
        assert!(
            !qa_policy
                .allowed_read_subpaths
                .iter()
                .any(|p| path_eq_ci(p, &canon_qa)),
            "non-allowlisted cwd under data_dir (qa-browser-profiles) must never be opened"
        );

        let bad_host = AgyPmSandboxHostContext {
            data_dir: Some(PathBuf::from("relative/data-dir")),
            lock_home: None,
            token_file: None,
            desk_port: None,
            attach_port: None,
        };
        let err = collect_default_read_policy_for(
            &clone_ws,
            None,
            Some(&bad_host),
            &env_entries,
            None,
            false,
            &other_provider_dirs(),
        )
        .expect_err("invalid data_dir must fail closed instead of dropping deny");
        assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);

        let no_home_err = collect_default_read_policy_for(
            &clone_ws,
            None,
            Some(&host),
            &[],
            None,
            false,
            &other_provider_dirs(),
        )
        .expect_err("missing HOME must fail closed instead of skipping credential denies");
        assert_eq!(no_home_err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);

        let rel_tok_host = AgyPmSandboxHostContext {
            data_dir: None,
            lock_home: None,
            token_file: Some(PathBuf::from("relative-install-token")),
            desk_port: None,
            attach_port: None,
        };
        let rel_tok_policy = collect_default_read_policy_for(
            &clone_ws,
            None,
            Some(&rel_tok_host),
            &env_entries,
            None,
            false,
            &other_provider_dirs(),
        )
        .expect("relative token_file should resolve against cwd");
        assert!(
            rel_tok_policy
                .denied_read_paths
                .iter()
                .any(|p| p.ends_with("relative-install-token"))
        );

        let parsed = parse_token_file_arg_from(["--port", "3000", "--token-file", "/tmp/tok"]);
        assert_eq!(parsed, Some(PathBuf::from("/tmp/tok")));
        assert_eq!(
            parse_token_file_arg_from(["--token-file=/tmp/tok2"]),
            Some(PathBuf::from("/tmp/tok2"))
        );

        let _ = fs::remove_dir_all(&temp_root);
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
