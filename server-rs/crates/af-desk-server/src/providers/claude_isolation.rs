use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::providers::{IsolationScope, ProviderError, TurnRequest};

pub const CLAUDE_ISOLATION_REJECTED_CODE: &str = "claude_isolation_path_rejected";
pub const CLAUDE_ISOLATION_SETTINGS_ERROR_CODE: &str = "claude_isolation_settings_unavailable";

pub const CLAUDE_SANDBOX_DENY_READ_PATTERNS: &[&str] = &[
    "~/.ssh",
    "~/.aws",
    "~/.gnupg",
    "~/.kube",
    "~/.docker",
    "~/.config/gh",
    "~/.netrc",
    "~/.npmrc",
    "~/.pypirc",
    "~/.git-credentials",
    "~/.codex",
    "~/.gemini",
];

const CLAUDE_DENY_SENSITIVE_SUBPATHS: &[(&str, bool)] = &[
    (".ssh", true),
    (".aws", true),
    (".gnupg", true),
    (".kube", true),
    (".docker", true),
    (".config/gh", true),
    (".netrc", false),
    (".npmrc", false),
    (".pypirc", false),
    (".git-credentials", false),
    (".codex", true),
    (".gemini", true),
];

const BLOCKED_SENSITIVE_SEGMENTS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".claude",
    ".codex",
    ".gemini",
];

const BLOCKED_SYSTEM_PREFIXES: &[&str] = &[
    "/etc",
    "/private/etc",
    "/System",
    "/Library",
    "/var/root",
    "/private/var/root",
    "/root",
    "/proc",
    "/sys",
    "/dev",
];

const DISALLOWED_CWD_ROOTS: &[&str] = &[
    "/tmp",
    "/private/tmp",
    "/var/tmp",
    "/private/var/tmp",
    "/var/folders",
    "/private/var/folders",
];

const MACOS_SYSTEM_ROOT_SYMLINKS: &[&str] = &["/tmp", "/var", "/etc"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeSessionIsolationPlan {
    pub settings_json: String,
    pub canonical_cwd: Option<PathBuf>,
    pub canonical_extra_readable_dirs: Vec<PathBuf>,
    pub canonical_attachments: Vec<PathBuf>,
}

fn reject_path(message: impl Into<String>) -> ProviderError {
    ProviderError::IsolationRejected {
        code: CLAUDE_ISOLATION_REJECTED_CODE,
        message: message.into(),
    }
}

fn reject_settings(message: impl Into<String>) -> ProviderError {
    ProviderError::IsolationRejected {
        code: CLAUDE_ISOLATION_SETTINGS_ERROR_CODE,
        message: message.into(),
    }
}

fn has_parent_dir_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    MACOS_SYSTEM_ROOT_SYMLINKS.contains(&raw.as_ref())
}

fn is_under_checked_temp_root(path: &Path) -> bool {
    const TEMP_OR_SYS_ROOTS: &[&str] = &[
        "/tmp",
        "/private/tmp",
        "/var",
        "/private/var",
        "/etc",
        "/private/etc",
    ];
    TEMP_OR_SYS_ROOTS
        .iter()
        .any(|prefix| path.starts_with(Path::new(prefix)))
}

fn is_blocked_sensitive_path(path: &Path, synthetic_home: Option<&Path>) -> bool {
    if path.parent().is_none() {
        return true;
    }
    if synthetic_home.is_some_and(|home| path == home) {
        return true;
    }
    if BLOCKED_SYSTEM_PREFIXES
        .iter()
        .any(|prefix| path == Path::new(prefix) || path.starts_with(Path::new(prefix)))
    {
        return true;
    }
    let normals: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().to_ascii_lowercase()),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect();
    if normals
        .iter()
        .any(|seg| BLOCKED_SENSITIVE_SEGMENTS.contains(&seg.as_str()))
    {
        return true;
    }
    normals
        .windows(2)
        .any(|pair| pair[0] == ".config" && pair[1] == "gh")
}

fn is_disallowed_cwd_root(path: &Path) -> bool {
    DISALLOWED_CWD_ROOTS
        .iter()
        .any(|root| path == Path::new(root))
}

fn has_disallowed_symlink(path: &Path) -> bool {
    let Ok(leaf_meta) = fs::symlink_metadata(path) else {
        return true;
    };
    if leaf_meta.file_type().is_symlink() {
        return true;
    }
    if let Some(parent) = path.parent()
        && parent.parent().is_some()
        && !is_macos_system_root_symlink(parent)
        && fs::symlink_metadata(parent).is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return true;
    }
    if !is_under_checked_temp_root(path) {
        return false;
    }
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component.as_os_str());
        if prefix.parent().is_none() || is_macos_system_root_symlink(&prefix) {
            continue;
        }
        if fs::symlink_metadata(&prefix).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return true;
        }
    }
    false
}

fn has_symlink_under_workspace(
    path: &Path,
    raw_cwd: Option<&Path>,
    canon_cwd: Option<&Path>,
) -> bool {
    let mut base_match = None;
    for candidate in [raw_cwd, canon_cwd].into_iter().flatten() {
        if path.starts_with(candidate) {
            base_match = Some(candidate);
            break;
        }
    }
    let Some(base) = base_match else {
        return false;
    };
    let Ok(rel) = path.strip_prefix(base) else {
        return false;
    };
    let mut cur = base.to_path_buf();
    for component in rel.components() {
        cur.push(component.as_os_str());
        if fs::symlink_metadata(&cur).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return true;
        }
    }
    false
}

fn check_lexical_escape(
    raw: &Path,
    canon: &Path,
    raw_cwd: Option<&Path>,
    canon_cwd: Option<&Path>,
    label: &str,
) -> Result<(), ProviderError> {
    if has_symlink_under_workspace(raw, raw_cwd, canon_cwd) {
        return Err(reject_path(format!(
            "Claude session {label} traverses a symlink inside workspace: {}",
            raw.display()
        )));
    }
    let lexically_in_cwd = [raw_cwd, canon_cwd]
        .into_iter()
        .flatten()
        .any(|base| raw.starts_with(base));
    if lexically_in_cwd
        && let Some(c_cwd) = canon_cwd
        && !canon.starts_with(c_cwd)
    {
        return Err(reject_path(format!(
            "Claude session {label} escapes workspace after canonicalization: {}",
            raw.display()
        )));
    }
    Ok(())
}

fn validate_basic_abs_path(raw: &Path, label: &str) -> Result<(), ProviderError> {
    if raw.as_os_str().is_empty() {
        return Err(reject_path(format!(
            "Claude session {label} must not be empty"
        )));
    }
    if !raw.is_absolute() {
        return Err(reject_path(format!(
            "Claude session {label} must be an absolute path: {}",
            raw.display()
        )));
    }
    if has_parent_dir_component(raw) {
        return Err(reject_path(format!(
            "Claude session {label} must not contain '..' traversal segments: {}",
            raw.display()
        )));
    }
    Ok(())
}

fn validate_directory_path(
    raw: &Path,
    label: &str,
    synthetic_home: Option<&Path>,
) -> Result<PathBuf, ProviderError> {
    validate_basic_abs_path(raw, label)?;
    if is_blocked_sensitive_path(raw, synthetic_home) || is_disallowed_cwd_root(raw) {
        return Err(reject_path(format!(
            "Claude session {label} targets a blocked path: {}",
            raw.display()
        )));
    }
    if has_disallowed_symlink(raw) {
        return Err(reject_path(format!(
            "Claude session {label} must not be or traverse a symlink: {}",
            raw.display()
        )));
    }
    let meta = fs::symlink_metadata(raw).map_err(|err| {
        reject_path(format!(
            "Claude session {label} is not accessible ({}): {err}",
            raw.display()
        ))
    })?;
    if !meta.file_type().is_dir() {
        return Err(reject_path(format!(
            "Claude session {label} must be a directory: {}",
            raw.display()
        )));
    }
    let canon = fs::canonicalize(raw).map_err(|err| {
        reject_path(format!(
            "Claude session {label} failed canonicalization ({}): {err}",
            raw.display()
        ))
    })?;
    if !canon.is_dir() {
        return Err(reject_path(format!(
            "Claude session {label} canonical target is not a directory: {}",
            canon.display()
        )));
    }
    if is_blocked_sensitive_path(&canon, synthetic_home) || is_disallowed_cwd_root(&canon) {
        return Err(reject_path(format!(
            "Claude session {label} resolves to a blocked path: {}",
            canon.display()
        )));
    }
    Ok(canon)
}

fn validate_attachment_path(
    raw: &Path,
    raw_cwd: Option<&Path>,
    canon_cwd: Option<&Path>,
    synthetic_home: Option<&Path>,
) -> Result<PathBuf, ProviderError> {
    validate_basic_abs_path(raw, "attachment")?;
    if is_blocked_sensitive_path(raw, synthetic_home) {
        return Err(reject_path(format!(
            "Claude session attachment targets a blocked path: {}",
            raw.display()
        )));
    }
    if has_disallowed_symlink(raw) {
        return Err(reject_path(format!(
            "Claude session attachment must not be or traverse a symlink: {}",
            raw.display()
        )));
    }
    let meta = fs::symlink_metadata(raw).map_err(|err| {
        reject_path(format!(
            "Claude session attachment is not accessible ({}): {err}",
            raw.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(reject_path(format!(
            "Claude session attachment must be a regular file: {}",
            raw.display()
        )));
    }
    let canon = fs::canonicalize(raw).map_err(|err| {
        reject_path(format!(
            "Claude session attachment failed canonicalization ({}): {err}",
            raw.display()
        ))
    })?;
    if !canon.is_file() {
        return Err(reject_path(format!(
            "Claude session attachment canonical target is not a file: {}",
            canon.display()
        )));
    }
    if is_blocked_sensitive_path(&canon, synthetic_home) {
        return Err(reject_path(format!(
            "Claude session attachment resolves to a blocked path: {}",
            canon.display()
        )));
    }
    check_lexical_escape(raw, &canon, raw_cwd, canon_cwd, "attachment")?;
    Ok(canon)
}

fn resolve_synthetic_home(request: &TurnRequest<'_>) -> Result<Option<PathBuf>, ProviderError> {
    let Some(raw_home) = request.account_env.env.get("HOME") else {
        return Ok(None);
    };
    let trimmed = raw_home.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let home_path = Path::new(trimmed);
    validate_basic_abs_path(home_path, "HOME")?;
    if fs::symlink_metadata(home_path).is_ok() {
        let canon = fs::canonicalize(home_path).map_err(|err| {
            reject_path(format!(
                "Claude session HOME failed canonicalization ({}): {err}",
                home_path.display()
            ))
        })?;
        return Ok(Some(canon));
    }
    Ok(Some(home_path.to_path_buf()))
}

fn push_unique_string(out: &mut Vec<String>, candidate: String) {
    if !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

fn format_abs_deny_rule(tool: &str, abs_path: &Path, is_dir: bool) -> Option<String> {
    let raw = abs_path.display().to_string();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let prefixed = if trimmed.starts_with('/') {
        format!("/{trimmed}")
    } else {
        format!("//{trimmed}")
    };
    if is_dir {
        Some(format!("{tool}({prefixed}/**)"))
    } else {
        Some(format!("{tool}({prefixed})"))
    }
}

pub fn build_claude_session_isolation_settings_json(
    synthetic_home: Option<&Path>,
) -> Result<String, ProviderError> {
    let mut deny_read: Vec<String> = CLAUDE_SANDBOX_DENY_READ_PATTERNS
        .iter()
        .map(|pat| (*pat).to_string())
        .collect();
    let mut perm_deny: Vec<String> = Vec::new();
    for &(subpath, is_dir) in CLAUDE_DENY_SENSITIVE_SUBPATHS {
        let suffix = if is_dir { "/**" } else { "" };
        push_unique_string(&mut perm_deny, format!("Read(~/{subpath}{suffix})"));
        push_unique_string(&mut perm_deny, format!("Edit(~/{subpath}{suffix})"));
    }

    if let Some(home) = synthetic_home {
        let canon_home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        for &(subpath, is_dir) in CLAUDE_DENY_SENSITIVE_SUBPATHS {
            let full = canon_home.join(subpath);
            push_unique_string(&mut deny_read, full.display().to_string());
            if let Some(rule) = format_abs_deny_rule("Read", &full, is_dir) {
                push_unique_string(&mut perm_deny, rule);
            }
            if let Some(rule) = format_abs_deny_rule("Edit", &full, is_dir) {
                push_unique_string(&mut perm_deny, rule);
            }
        }
    }

    let settings: Value = json!({
        "permissions": {
            "blockReadsOutsideWorkingDirectories": true,
            "blockWritesOutsideWorkingDirectories": true,
            "deny": perm_deny,
        },
        "sandbox": {
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
            "enabled": true,
            "failIfUnavailable": true,
            "filesystem": {
                "denyRead": deny_read,
            },
        },
    });
    serde_json::to_string(&settings).map_err(|err| {
        reject_settings(format!(
            "Failed to serialize Claude session isolation settings: {err}"
        ))
    })
}

pub fn validate_and_build_claude_session_isolation(
    request: &TurnRequest<'_>,
) -> Result<Option<ClaudeSessionIsolationPlan>, ProviderError> {
    if request.isolation != IsolationScope::Session {
        return Ok(None);
    }
    if request.cwd.is_none()
        && request.attachments.is_empty()
        && request.extra_readable_dirs.is_empty()
    {
        return Ok(None);
    }

    let synthetic_home = resolve_synthetic_home(request)?;
    let canon_cwd = match request.cwd {
        Some(raw_cwd) => Some(validate_directory_path(
            raw_cwd,
            "cwd",
            synthetic_home.as_deref(),
        )?),
        None => None,
    };

    let mut canonical_extra_readable_dirs = Vec::with_capacity(request.extra_readable_dirs.len());
    for extra_dir in request.extra_readable_dirs {
        let canon_dir =
            validate_directory_path(extra_dir, "extra_readable_dir", synthetic_home.as_deref())?;
        check_lexical_escape(
            extra_dir,
            &canon_dir,
            request.cwd,
            canon_cwd.as_deref(),
            "extra_readable_dir",
        )?;
        canonical_extra_readable_dirs.push(canon_dir);
    }

    let mut canonical_attachments = Vec::with_capacity(request.attachments.len());
    for att in request.attachments {
        let canon_att = validate_attachment_path(
            &att.path,
            request.cwd,
            canon_cwd.as_deref(),
            synthetic_home.as_deref(),
        )?;
        canonical_attachments.push(canon_att);
    }

    let settings_json = build_claude_session_isolation_settings_json(synthetic_home.as_deref())?;
    Ok(Some(ClaudeSessionIsolationPlan {
        settings_json,
        canonical_cwd: canon_cwd,
        canonical_extra_readable_dirs,
        canonical_attachments,
    }))
}
