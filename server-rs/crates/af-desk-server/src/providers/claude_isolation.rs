use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::providers::drivers::isolated_bin_dir_from_env;
use crate::providers::login_dirs::LoginDirs;
use crate::providers::{
    AccountRuntimeEnv, IsolationScope, ProviderDescriptor, ProviderError, SupportedProvider,
    TurnRequest, private_home_dirs_of_other_providers, registered_descriptors,
};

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
    "~/.claude/.credentials.json",
    "~/.claude.json",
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
    (".claude/.credentials.json", false),
    (".claude.json", false),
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
];

const BLOCKED_SYSTEM_PREFIXES: &[&str] = &[
    "/etc",
    "/private/etc",
    "/system",
    "/library",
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
    "/users",
    "/home",
];

const MACOS_SYSTEM_ROOT_SYMLINKS: &[&str] = &["/tmp", "/var", "/etc"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeSessionIsolationPlan {
    pub settings_json: String,
    pub canonical_cwd: Option<PathBuf>,
    pub canonical_extra_readable_dirs: Vec<PathBuf>,
    pub canonical_attachments: Vec<PathBuf>,
    pub add_dirs: Vec<PathBuf>,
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

fn normalize_lexical_components(path: &Path, label: &str) -> Result<PathBuf, ProviderError> {
    if path.as_os_str().is_empty() {
        return Err(reject_path(format!(
            "Claude session {label} must not be empty"
        )));
    }
    if !path.is_absolute() {
        return Err(reject_path(format!(
            "Claude session {label} must be an absolute path: {}",
            path.display()
        )));
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(reject_path(format!(
                    "Claude session {label} must not contain '..' traversal segments: {}",
                    path.display()
                )));
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    Ok(normalized)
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

fn is_blocked_sensitive_path(path: &Path, synthetic_home: Option<&Path>) -> bool {
    if path.parent().is_none() {
        return true;
    }
    if synthetic_home.is_some_and(|home| path_eq_ci(path, home)) {
        return true;
    }
    if BLOCKED_SYSTEM_PREFIXES
        .iter()
        .any(|prefix| path_starts_with_ci(path, Path::new(prefix)))
    {
        return true;
    }
    let normals = normalized_components_lower(path);
    if BLOCKED_SENSITIVE_SEGMENTS
        .iter()
        .copied()
        .chain(registered_descriptors().flat_map(ProviderDescriptor::private_home_dirs))
        .map(|blocked| blocked.split('/').collect::<Vec<_>>())
        .any(|blocked| normals.windows(blocked.len()).any(|segs| segs == blocked))
    {
        return true;
    }
    normals
        .windows(2)
        .any(|pair| pair[0] == ".config" && pair[1] == "gh")
}

pub fn is_disallowed_cwd_root(path: &Path) -> bool {
    if DISALLOWED_CWD_ROOTS
        .iter()
        .any(|root| path_eq_ci(path, Path::new(root)))
    {
        return true;
    }
    let normals = normalized_components_lower(path);
    normals.len() == 2 && matches!(normals[0].as_str(), "users" | "home")
}

pub fn ensure_no_disallowed_symlinks(normalized: &Path, label: &str) -> Result<(), ProviderError> {
    let mut prefix = PathBuf::new();
    for component in normalized.components() {
        match component {
            Component::Prefix(p) => {
                prefix.push(p.as_os_str());
                continue;
            }
            Component::RootDir => {
                prefix.push(Component::RootDir.as_os_str());
                continue;
            }
            Component::CurDir | Component::ParentDir => continue,
            Component::Normal(part) => prefix.push(part),
        }
        if is_macos_system_root_symlink(&prefix) {
            continue;
        }
        let meta = fs::symlink_metadata(&prefix).map_err(|err| {
            reject_path(format!(
                "Claude session {label} component is not accessible ({}): {err}",
                prefix.display()
            ))
        })?;
        if meta.file_type().is_symlink() {
            return Err(reject_path(format!(
                "Claude session {label} must not be or traverse a symlink ({}): {}",
                prefix.display(),
                normalized.display()
            )));
        }
    }
    Ok(())
}

fn check_lexical_escape(
    normalized: &Path,
    canon: &Path,
    norm_cwd: Option<&Path>,
    canon_cwd: Option<&Path>,
    label: &str,
) -> Result<(), ProviderError> {
    let lexically_in_cwd = [norm_cwd, canon_cwd]
        .into_iter()
        .flatten()
        .any(|base| path_starts_with_ci(normalized, base));
    if lexically_in_cwd
        && let Some(c_cwd) = canon_cwd
        && !path_starts_with_ci(canon, c_cwd)
    {
        return Err(reject_path(format!(
            "Claude session {label} escapes workspace after canonicalization: {}",
            normalized.display()
        )));
    }
    Ok(())
}

fn validate_directory_path(
    raw: &Path,
    label: &str,
    synthetic_home: Option<&Path>,
) -> Result<(PathBuf, PathBuf), ProviderError> {
    let normalized = normalize_lexical_components(raw, label)?;
    if is_blocked_sensitive_path(&normalized, synthetic_home) || is_disallowed_cwd_root(&normalized)
    {
        return Err(reject_path(format!(
            "Claude session {label} targets a blocked path: {}",
            normalized.display()
        )));
    }
    ensure_no_disallowed_symlinks(&normalized, label)?;
    let meta = fs::symlink_metadata(&normalized).map_err(|err| {
        reject_path(format!(
            "Claude session {label} is not accessible ({}): {err}",
            normalized.display()
        ))
    })?;
    if !meta.file_type().is_dir() {
        return Err(reject_path(format!(
            "Claude session {label} must be a directory: {}",
            normalized.display()
        )));
    }
    let canon = fs::canonicalize(&normalized).map_err(|err| {
        reject_path(format!(
            "Claude session {label} failed canonicalization ({}): {err}",
            normalized.display()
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
    Ok((normalized, canon))
}

fn validate_attachment_path(
    raw: &Path,
    norm_cwd: Option<&Path>,
    canon_cwd: Option<&Path>,
    synthetic_home: Option<&Path>,
) -> Result<PathBuf, ProviderError> {
    let normalized = normalize_lexical_components(raw, "attachment")?;
    if is_blocked_sensitive_path(&normalized, synthetic_home) {
        return Err(reject_path(format!(
            "Claude session attachment targets a blocked path: {}",
            normalized.display()
        )));
    }
    let Some(norm_parent) = normalized.parent() else {
        return Err(reject_path(format!(
            "Claude session attachment must have a valid parent directory: {}",
            normalized.display()
        )));
    };
    if is_blocked_sensitive_path(norm_parent, synthetic_home) || is_disallowed_cwd_root(norm_parent)
    {
        return Err(reject_path(format!(
            "Claude session attachment parent targets a blocked or disallowed root: {}",
            norm_parent.display()
        )));
    }
    ensure_no_disallowed_symlinks(&normalized, "attachment")?;
    let meta = fs::symlink_metadata(&normalized).map_err(|err| {
        reject_path(format!(
            "Claude session attachment is not accessible ({}): {err}",
            normalized.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(reject_path(format!(
            "Claude session attachment must be a regular file: {}",
            normalized.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(reject_path(format!(
                "Claude session attachment must not be a hardlink: {}",
                normalized.display()
            )));
        }
    }
    let canon = fs::canonicalize(&normalized).map_err(|err| {
        reject_path(format!(
            "Claude session attachment failed canonicalization ({}): {err}",
            normalized.display()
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
    let Some(canon_parent) = canon.parent() else {
        return Err(reject_path(format!(
            "Claude session attachment canonical parent is missing: {}",
            canon.display()
        )));
    };
    if is_blocked_sensitive_path(canon_parent, synthetic_home)
        || is_disallowed_cwd_root(canon_parent)
    {
        return Err(reject_path(format!(
            "Claude session attachment canonical parent resolves to a blocked or disallowed root: {}",
            canon_parent.display()
        )));
    }
    check_lexical_escape(&normalized, &canon, norm_cwd, canon_cwd, "attachment")?;
    Ok(canon)
}

fn normalize_env_dir_value(
    raw_val: &str,
    var_name: &str,
) -> Result<Option<PathBuf>, ProviderError> {
    let trimmed = raw_val.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = normalize_lexical_components(Path::new(trimmed), var_name)?;
    if fs::symlink_metadata(&normalized).is_ok() {
        let canon = fs::canonicalize(&normalized).map_err(|err| {
            reject_path(format!(
                "Claude session {var_name} failed canonicalization ({}): {err}",
                normalized.display()
            ))
        })?;
        return Ok(Some(canon));
    }
    Ok(Some(normalized))
}

fn resolve_env_dir(
    request: &TurnRequest<'_>,
    var_name: &str,
) -> Result<Option<PathBuf>, ProviderError> {
    let Some(raw_val) = request.account_env.env.get(var_name) else {
        return Ok(None);
    };
    normalize_env_dir_value(raw_val, var_name)
}

pub fn resolve_effective_claude_config_dir_with(
    account_env: &AccountRuntimeEnv,
    inherited_value: Option<&str>,
    isolated_env_active: bool,
) -> Result<Option<PathBuf>, ProviderError> {
    if let Some(override_val) = account_env.env.get("CLAUDE_CONFIG_DIR") {
        return normalize_env_dir_value(override_val, "CLAUDE_CONFIG_DIR");
    }
    if account_env
        .env_remove
        .iter()
        .any(|key| key == "CLAUDE_CONFIG_DIR")
    {
        return Ok(None);
    }
    if isolated_env_active {
        return Ok(None);
    }
    match inherited_value {
        Some(raw) => normalize_env_dir_value(raw, "CLAUDE_CONFIG_DIR"),
        None => Ok(None),
    }
}

fn resolve_effective_claude_config_dir(
    request: &TurnRequest<'_>,
) -> Result<Option<PathBuf>, ProviderError> {
    let inherited = std::env::var("CLAUDE_CONFIG_DIR").ok();
    resolve_effective_claude_config_dir_with(
        request.account_env,
        inherited.as_deref(),
        isolated_bin_dir_from_env().is_some(),
    )
}

fn push_unique_string(out: &mut Vec<String>, candidate: String) {
    if !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

fn push_unique_path(out: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !candidate.as_os_str().is_empty() && !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

pub(crate) fn escape_claude_glob_path(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '*' | '?' | '[' | ']') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn format_abs_deny_rule(tool: &str, abs_path: &Path, is_dir: bool) -> Option<String> {
    let raw = abs_path.display().to_string();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let escaped = escape_claude_glob_path(trimmed);
    let prefixed = if escaped.starts_with('/') {
        format!("/{escaped}")
    } else {
        format!("//{escaped}")
    };
    if is_dir {
        Some(format!("{tool}({prefixed}/**)"))
    } else {
        Some(format!("{tool}({prefixed})"))
    }
}

fn add_abs_deny_target(
    deny_read: &mut Vec<String>,
    perm_deny: &mut Vec<String>,
    full_path: &Path,
    is_dir: bool,
) {
    push_unique_string(deny_read, full_path.display().to_string());
    if let Some(rule) = format_abs_deny_rule("Read", full_path, is_dir) {
        push_unique_string(perm_deny, rule);
    }
    if let Some(rule) = format_abs_deny_rule("Edit", full_path, is_dir) {
        push_unique_string(perm_deny, rule);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn build_claude_session_isolation_settings_json_for_env(
    synthetic_home: Option<&Path>,
    claude_config_dir: Option<&Path>,
) -> Result<String, ProviderError> {
    build_claude_session_isolation_settings_json_for_env_with_ask(
        synthetic_home,
        claude_config_dir,
        &[],
    )
}

fn denied_home_subpaths() -> impl Iterator<Item = (&'static str, bool)> {
    CLAUDE_DENY_SENSITIVE_SUBPATHS.iter().copied().chain(
        private_home_dirs_of_other_providers(SupportedProvider::Claude).map(|dir| (dir, true)),
    )
}

fn canonicalize_dir_or_clone(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn build_claude_session_isolation_settings_json_for_env_with_ask(
    synthetic_home: Option<&Path>,
    claude_config_dir: Option<&Path>,
    ask_tools: &[&str],
) -> Result<String, ProviderError> {
    let mut deny_read: Vec<String> = CLAUDE_SANDBOX_DENY_READ_PATTERNS
        .iter()
        .map(|pat| (*pat).to_string())
        .chain(
            private_home_dirs_of_other_providers(SupportedProvider::Claude)
                .map(|dir| format!("~/{dir}")),
        )
        .collect();
    let mut perm_deny: Vec<String> = Vec::new();
    for (subpath, is_dir) in denied_home_subpaths() {
        let suffix = if is_dir { "/**" } else { "" };
        push_unique_string(&mut perm_deny, format!("Read(~/{subpath}{suffix})"));
        push_unique_string(&mut perm_deny, format!("Edit(~/{subpath}{suffix})"));
    }

    if let Some(home) = synthetic_home {
        let canon_home = canonicalize_dir_or_clone(home);
        for (subpath, is_dir) in denied_home_subpaths() {
            let full = canon_home.join(subpath);
            add_abs_deny_target(&mut deny_read, &mut perm_deny, &full, is_dir);
        }
    }

    if let Some(cfg_dir) = claude_config_dir {
        let canon_cfg = canonicalize_dir_or_clone(cfg_dir);
        let cred_file = canon_cfg.join(".credentials.json");
        add_abs_deny_target(&mut deny_read, &mut perm_deny, &cred_file, false);
    }

    let mut permissions = serde_json::Map::new();
    permissions.insert(
        "blockReadsOutsideWorkingDirectories".to_string(),
        json!(true),
    );
    permissions.insert(
        "blockWritesOutsideWorkingDirectories".to_string(),
        json!(true),
    );
    permissions.insert("deny".to_string(), json!(perm_deny));
    if !ask_tools.is_empty() {
        permissions.insert("ask".to_string(), json!(ask_tools));
    }

    let settings: Value = json!({
        "permissions": Value::Object(permissions),
        "sandbox": {
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
            "enabled": true,
            "failIfUnavailable": true,
            "filesystem": {
                "denyRead": deny_read,
                "disabled": false,
            },
        },
    });
    serde_json::to_string(&settings).map_err(|err| {
        reject_settings(format!(
            "Failed to serialize Claude session isolation settings: {err}"
        ))
    })
}

fn extend_string_list(object: &mut Value, key: &str, items: impl IntoIterator<Item = String>) {
    let list = &mut object[key];
    if !list.is_array() {
        *list = json!([]);
    }
    if let Some(list) = list.as_array_mut() {
        list.extend(items.into_iter().map(Value::from));
    }
}

pub(crate) fn deny_add_dir_edits(
    args: &mut Vec<String>,
    value_at: &mut Option<usize>,
    effective_cwd: Option<&Path>,
    dirs: &[PathBuf],
) {
    let canon_cwd = effective_cwd.map(canonicalize_dir_or_clone);
    let mut rules = Vec::new();
    for dir in dirs {
        let canon_dir = canonicalize_dir_or_clone(dir);
        if canon_cwd
            .as_ref()
            .is_some_and(|cwd| cwd == &canon_dir || cwd.starts_with(&canon_dir))
        {
            continue;
        }
        if let Some(rule) = format_abs_deny_rule("Edit", dir, true) {
            push_unique_string(&mut rules, rule);
        }
        if canon_dir != *dir
            && let Some(rule) = format_abs_deny_rule("Edit", &canon_dir, true)
        {
            push_unique_string(&mut rules, rule);
        }
    }
    if rules.is_empty() {
        return;
    }
    let mut settings = match *value_at {
        Some(at) => match args.get(at).map(|raw| serde_json::from_str::<Value>(raw)) {
            Some(Ok(settings)) if settings.is_object() => settings,
            _ => return,
        },
        None => json!({}),
    };
    let existing: Vec<String> = settings["permissions"]["deny"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let new_rules: Vec<String> = rules
        .into_iter()
        .filter(|rule| !existing.iter().any(|cur| cur == rule))
        .collect();
    if new_rules.is_empty() {
        return;
    }
    extend_string_list(&mut settings["permissions"], "deny", new_rules);
    let serialized = settings.to_string();
    match *value_at {
        Some(at) => args[at] = serialized,
        None => {
            args.extend(["--settings".to_string(), serialized]);
            *value_at = Some(args.len() - 1);
        }
    }
}

pub(crate) fn deny_login_dirs(
    args: &mut Vec<String>,
    value_at: Option<usize>,
    dirs: &LoginDirs,
) -> bool {
    let mut settings = match value_at {
        Some(at) => match args.get(at).map(|raw| serde_json::from_str::<Value>(raw)) {
            Some(Ok(settings)) if settings.is_object() => settings,
            _ => return false,
        },
        None => json!({}),
    };
    let rules = dirs.closed().into_iter().flat_map(|dir| {
        ["Read", "Edit"].into_iter().flat_map(move |tool| {
            [true, false]
                .into_iter()
                .filter_map(|is_dir| format_abs_deny_rule(tool, &dir, is_dir))
                .collect::<Vec<_>>()
        })
    });
    extend_string_list(&mut settings["permissions"], "deny", rules);
    if settings.get("sandbox").is_some() {
        extend_string_list(
            &mut settings["sandbox"]["filesystem"],
            "denyRead",
            dirs.closed().iter().map(|dir| dir.display().to_string()),
        );
    }
    let settings = settings.to_string();
    match value_at {
        Some(at) => args[at] = settings,
        None => args.extend(["--settings".to_string(), settings]),
    }
    true
}

#[cfg(any(test, feature = "test-support"))]
pub fn build_claude_session_isolation_settings_json(
    synthetic_home: Option<&Path>,
) -> Result<String, ProviderError> {
    build_claude_session_isolation_settings_json_for_env(synthetic_home, None)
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

    let synthetic_home = resolve_env_dir(request, "HOME")?;
    let claude_config_dir = resolve_effective_claude_config_dir(request)?;
    let (norm_cwd, canon_cwd) = match request.cwd {
        Some(raw_cwd) => {
            let (norm, canon) = validate_directory_path(raw_cwd, "cwd", synthetic_home.as_deref())?;
            (Some(norm), Some(canon))
        }
        None => (None, None),
    };

    let mut canonical_attachments = Vec::with_capacity(request.attachments.len());
    let mut add_dirs = Vec::new();
    for att in request.attachments {
        let canon_att = validate_attachment_path(
            &att.path,
            norm_cwd.as_deref(),
            canon_cwd.as_deref(),
            synthetic_home.as_deref(),
        )?;
        if let Some(parent) = canon_att.parent() {
            push_unique_path(&mut add_dirs, parent.to_path_buf());
        }
        canonical_attachments.push(canon_att);
    }

    let extra_dirs = request.allowed_extra_readable_dirs();
    let mut canonical_extra_readable_dirs = Vec::with_capacity(extra_dirs.len());
    for extra_dir in extra_dirs {
        let (norm_dir, canon_dir) =
            validate_directory_path(extra_dir, "extra_readable_dir", synthetic_home.as_deref())?;
        check_lexical_escape(
            &norm_dir,
            &canon_dir,
            norm_cwd.as_deref(),
            canon_cwd.as_deref(),
            "extra_readable_dir",
        )?;
        push_unique_path(&mut add_dirs, canon_dir.clone());
        if norm_dir != canon_dir {
            push_unique_path(&mut add_dirs, norm_dir);
        }
        canonical_extra_readable_dirs.push(canon_dir);
    }

    let ask_tools: &[&str] = match request.permission.policy() {
        crate::cli_turn_types::TurnPermissionPolicy::Supervised => {
            crate::tool_approvals::CLAUDE_SUPERVISED_ASK_TOOLS
        }
        crate::cli_turn_types::TurnPermissionPolicy::WorkspaceAutoEdit
            if super::claude::ClaudeAdapter::uses_interactive_stdio(
                request.permission,
                request.isolation,
            ) =>
        {
            crate::turn_control_wire::CLAUDE_AUTO_EDIT_ASK_TOOLS
        }
        crate::cli_turn_types::TurnPermissionPolicy::ReadOnly
        | crate::cli_turn_types::TurnPermissionPolicy::UnattendedReject
        | crate::cli_turn_types::TurnPermissionPolicy::BotWorkspaceWrite
        | crate::cli_turn_types::TurnPermissionPolicy::WorkspaceAutoEdit
        | crate::cli_turn_types::TurnPermissionPolicy::FullBypass => &[],
    };
    let settings_json = build_claude_session_isolation_settings_json_for_env_with_ask(
        synthetic_home.as_deref(),
        claude_config_dir.as_deref(),
        ask_tools,
    )?;
    Ok(Some(ClaudeSessionIsolationPlan {
        settings_json,
        canonical_cwd: canon_cwd,
        canonical_extra_readable_dirs,
        canonical_attachments,
        add_dirs,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_isolation_denies_every_other_provider_settings_dir_but_not_its_own() {
        let fake_home =
            std::env::temp_dir().join(format!("af-claude-iso-providers-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&fake_home).expect("mkdir fake_home");
        let canon_home = fs::canonicalize(&fake_home).expect("canon fake_home");
        let settings: Value = serde_json::from_str(
            &build_claude_session_isolation_settings_json(Some(&fake_home)).unwrap(),
        )
        .unwrap();
        let listed = |pointer: &str, wanted: &str| {
            settings
                .pointer(pointer)
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .any(|entry| entry.as_str() == Some(wanted))
        };
        for descriptor in registered_descriptors() {
            let is_other = descriptor.id != SupportedProvider::Claude.descriptor().id;
            for dir in descriptor.private_home_dirs() {
                assert_eq!(
                    listed("/sandbox/filesystem/denyRead", &format!("~/{dir}")),
                    is_other,
                    "{dir}"
                );
                let abs_target = canon_home.join(dir).display().to_string();
                assert_eq!(
                    listed("/sandbox/filesystem/denyRead", &abs_target),
                    is_other,
                    "{abs_target}"
                );
                for tool in ["Read", "Edit"] {
                    assert_eq!(
                        listed("/permissions/deny", &format!("{tool}(~/{dir}/**)")),
                        is_other,
                        "{tool} {dir}"
                    );
                }
                assert!(is_blocked_sensitive_path(
                    &Path::new("/work/repo").join(dir),
                    None
                ));
                assert!(!is_blocked_sensitive_path(
                    &Path::new("/work/repo").join(dir.trim_start_matches('.')),
                    None
                ));
            }
        }
        let _ = fs::remove_dir_all(&fake_home);
    }
}
