pub use af_policy::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const MAX_POLICY_SYMLINK_HOPS: usize = 16;

pub const FORBIDDEN_CONFIG_FILENAMES: &[&str] = &[
    ".credentials.json",
    "auth.json",
    "credentials.json",
    "oauth_creds.json",
    "secrets.json",
    "remote-access.json",
    ".env",
    ".netrc",
    ".npmrc",
    ".pypirc",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
];

pub const FORBIDDEN_CONFIG_EXTENSIONS: &[&str] =
    &[".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"];

pub const HOME_CONFIG_ALLOWED_PREFIXES: &[&str] = &[
    ".claude/",
    ".codex/",
    ".gemini/antigravity-cli/",
    ".gemini/config/skills/",
    ".agents/",
];

pub const HOME_CONFIG_ALLOWED_FILES: &[&str] = &[".gemini/GEMINI.md"];

pub const FORBIDDEN_PROVIDER_HISTORY_DIRS: &[&str] = &[
    "log",
    "logs",
    "child-logs",
    "brain",
    "sessions",
    "archived_sessions",
    "conversations",
    "transcripts",
    "history",
    "file-history",
    "dictation-history",
    "debug",
    "crash",
    "crashes",
    "memtrace",
    "paste-cache",
    "shell-snapshots",
    "shell_snapshots",
    "turn-diff-snapshots",
    "telemetry",
    "annotations",
    "projects",
    "attachments",
    "uploads",
];

pub const FORBIDDEN_PROVIDER_HISTORY_FILES: &[&str] = &[
    "history.jsonl",
    "history.sqlite",
    "session_index.jsonl",
    "session_index.jsonl.lock",
    "transcription-history.jsonl",
    "active_sessions.json",
    "active_sessions.json.lock",
    "conversation_summaries.db",
    "cli.log",
    ".codex-global-state.json",
];

pub fn fold_provider_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for ch in segment.chars() {
        match ch {
            '\u{017f}' => out.push('s'),
            '\u{00df}' => out.push_str("ss"),
            '\u{fb06}' => out.push_str("st"),
            '\u{212a}' => out.push('k'),
            '\u{0130}' | '\u{0131}' => out.push('i'),
            '\u{2126}' => out.push('\u{03c9}'),
            '\u{212b}' => out.push('\u{00e5}'),
            _ => {
                for lower in ch.to_lowercase() {
                    out.push(lower);
                }
            }
        }
    }
    out
}

fn strip_history_backup_suffixes(mut name: String) -> String {
    loop {
        if let Some(stripped) = name.strip_suffix('~') {
            name = stripped.to_string();
            continue;
        }
        let mut changed = false;
        for suffix in [".bak", ".old", ".orig", ".tmp", ".backup", ".swp", ".lock"] {
            if let Some(stripped) = name.strip_suffix(suffix) {
                name = stripped.to_string();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    name
}

fn is_history_tail(after: &str) -> bool {
    if after.is_empty() || after.starts_with('~') {
        return true;
    }
    let Some(rest) = after.strip_prefix('.').or_else(|| after.strip_prefix('-')) else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let head = rest.split(['.', '-', '~']).next().unwrap_or(rest);
    if !head.is_empty() && head.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    matches!(
        head,
        "bak"
            | "old"
            | "orig"
            | "tmp"
            | "backup"
            | "swp"
            | "lock"
            | "previous"
            | "prev"
            | "gz"
            | "gzip"
            | "bz2"
            | "xz"
            | "zst"
            | "zip"
            | "wal"
            | "shm"
            | "journal"
    )
}

fn is_forbidden_provider_history_file_name(name: &str) -> bool {
    if FORBIDDEN_PROVIDER_HISTORY_FILES.contains(&name) {
        return true;
    }
    if let Some(rest) = name.strip_prefix(".codex-global-state.json")
        && (rest.is_empty()
            || rest.starts_with('.')
            || rest.starts_with('-')
            || rest.starts_with('~'))
    {
        return true;
    }
    false
}

fn has_forbidden_provider_history_extension(leaf_folded: &str) -> bool {
    for ext in [".jsonl", ".log", ".sqlite", ".sqlite3", ".db"] {
        let mut search_from = 0;
        while let Some(rel_pos) = leaf_folded[search_from..].find(ext) {
            let after_idx = search_from + rel_pos + ext.len();
            if is_history_tail(&leaf_folded[after_idx..]) {
                return true;
            }
            search_from = after_idx;
        }
    }
    false
}

pub fn is_forbidden_provider_history_rel_path(sub_rel: &str) -> bool {
    let norm = normalize_slash_path(sub_rel);
    let parts: Vec<&str> = norm
        .trim_start_matches('/')
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    let Some(&first) = parts.first() else {
        return false;
    };
    let first_folded = fold_provider_path_segment(first);
    if FORBIDDEN_PROVIDER_HISTORY_DIRS.contains(&first_folded.as_str()) {
        return true;
    }
    let leaf = parts.last().copied().unwrap_or(first);
    let leaf_folded = fold_provider_path_segment(leaf);
    if is_forbidden_provider_history_file_name(&leaf_folded) {
        return true;
    }
    let leaf_stem = strip_history_backup_suffixes(leaf_folded.clone());
    if is_forbidden_provider_history_file_name(&leaf_stem) {
        return true;
    }
    has_forbidden_provider_history_extension(&leaf_folded)
        || has_forbidden_provider_history_extension(&leaf_stem)
}

fn native_home_config_root(rel: &str) -> Option<&'static str> {
    for root in [".grok", ".gemini/config"] {
        let Some(path) = rel
            .strip_prefix(root)
            .and_then(|path| path.strip_prefix('/'))
        else {
            continue;
        };
        let mut parts = path.split('/');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some("agents"), Some(file), None, None)
                if !file.starts_with('.') && file.ends_with(".md") =>
            {
                return Some(root);
            }
            (Some("skills"), Some(name), Some("SKILL.md"), None)
                if !name.is_empty() && !name.starts_with('.') =>
            {
                return Some(root);
            }
            _ => return None,
        }
    }
    None
}

pub fn is_allowed_home_config_relative_path(normalized_rel: &str) -> bool {
    native_home_config_root(normalized_rel).is_some()
        || HOME_CONFIG_ALLOWED_FILES.contains(&normalized_rel)
        || HOME_CONFIG_ALLOWED_PREFIXES
            .iter()
            .any(|prefix| normalized_rel.starts_with(prefix))
}

const AGENTFLOW_INSTRUCTIONS_FILE: &str = "INSTRUCTIONS.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PolicyAutonomyLevel {
    ReadOnly,
    Supervised,
    Auto,
    Full,
}

impl PolicyAutonomyLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Supervised => "supervised",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }
}

impl From<AutonomyLevel> for PolicyAutonomyLevel {
    fn from(level: AutonomyLevel) -> Self {
        match level {
            AutonomyLevel::ReadOnly => Self::ReadOnly,
            AutonomyLevel::Supervised => Self::Supervised,
            AutonomyLevel::WorkspaceAuto => Self::Auto,
            AutonomyLevel::Full => Self::Full,
        }
    }
}

impl From<PolicyAutonomyLevel> for AutonomyLevel {
    fn from(level: PolicyAutonomyLevel) -> Self {
        match level {
            PolicyAutonomyLevel::ReadOnly => Self::ReadOnly,
            PolicyAutonomyLevel::Supervised => Self::Supervised,
            PolicyAutonomyLevel::Auto => Self::WorkspaceAuto,
            PolicyAutonomyLevel::Full => Self::Full,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PolicyAutonomySource {
    Request,
    ProjectOverride,
    GlobalDefault,
    RoleDefault,
    AutomationApproved,
    SurfaceDefault,
}

impl PolicyAutonomySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::ProjectOverride => "project_override",
            Self::GlobalDefault => "global_default",
            Self::RoleDefault => "role_default",
            Self::AutomationApproved => "automation_approved",
            Self::SurfaceDefault => "surface_default",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PolicyAutonomyRestrictionReason {
    PlanMode,
    RoleReadOnly,
    OwnerCap,
    UnattendedCap,
    BlackboxCap,
    ParentCap,
    NonOwnerGrant,
}

impl PolicyAutonomyRestrictionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlanMode => "plan_mode",
            Self::RoleReadOnly => "role_read_only",
            Self::OwnerCap => "owner_cap",
            Self::UnattendedCap => "unattended_cap",
            Self::BlackboxCap => "blackbox_cap",
            Self::ParentCap => "parent_cap",
            Self::NonOwnerGrant => "non_owner_grant",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PolicyAutonomyRestriction {
    pub reason: PolicyAutonomyRestrictionReason,
    pub cap: PolicyAutonomyLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigWriteRoot {
    Project,
    Agentflow,
    Home,
    Claude,
    Codex,
    Agy,
    AutoMemory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigWritePolicyInput<'a> {
    pub root: ConfigWriteRoot,
    pub resolved_base_dir: &'a str,
    pub normalized_rel: &'a str,
    pub resolved_target: &'a str,
    pub resolved_data_dir: &'a str,
    pub resolved_home_dir: Option<&'a str>,
    pub protected_login_dirs: &'a [String],
}

fn join_normalized_path(base: &str, rel: &str) -> String {
    let norm_base = normalize_slash_path(base);
    let norm_rel = normalize_slash_path(rel);
    let trimmed_rel = norm_rel.trim_start_matches('/');
    if norm_base.is_empty() {
        trimmed_rel.to_string()
    } else if trimmed_rel.is_empty() {
        norm_base
    } else if norm_base == "/" {
        format!("/{trimmed_rel}")
    } else {
        format!("{norm_base}/{trimmed_rel}")
    }
}

fn path_strictly_under_folded(target_folded: &str, dir_folded: &str) -> bool {
    if dir_folded.is_empty() || dir_folded == "/" {
        return false;
    }
    target_folded
        .strip_prefix(dir_folded)
        .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1)
}

pub fn normalize_lexical_path(path: &Path) -> String {
    let mut current = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => current.push(p.as_os_str()),
            Component::RootDir => current.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => match current.components().next_back() {
                Some(Component::Normal(_)) => {
                    current.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                None | Some(Component::ParentDir | Component::CurDir) => {
                    current.push(Component::ParentDir);
                }
            },
            Component::Normal(seg) => current.push(seg),
        }
    }
    normalize_slash_path(&current.to_string_lossy())
}

#[cfg(target_os = "macos")]
fn is_shared_with_data_volume(root: &Path, data_volume: &Path, parts: &[Component<'_>]) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |base: &Path, end: usize| {
        let path: PathBuf = base
            .components()
            .chain(parts[..end].iter().copied())
            .collect();
        let meta = fs::symlink_metadata(path).ok()?;
        (!meta.file_type().is_symlink()).then(|| (meta.dev(), meta.ino()))
    };
    (1..=parts.len())
        .map_while(|end| Some(id(root, end)? == id(data_volume, end)?))
        .any(|shared| shared)
}

#[cfg(target_os = "macos")]
pub fn usual_path_spelling(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return Some(path.to_path_buf());
    }
    let parts: Vec<Component<'_>> = path
        .components()
        .filter(|part| matches!(part, Component::Normal(_) | Component::ParentDir))
        .collect();
    let mut rest = parts.as_slice();
    loop {
        let starts_with = |names: &[&str]| {
            rest.len() >= names.len()
                && names
                    .iter()
                    .zip(rest)
                    .all(|(name, part)| part.as_os_str().eq_ignore_ascii_case(name))
        };
        let skipped = if starts_with(&[".vol"]) {
            return None;
        } else if starts_with(&[".nofollow"]) {
            1
        } else if starts_with(&[".resolve"]) {
            2
        } else if starts_with(&["System", "Volumes", "Data"])
            && !rest.contains(&Component::ParentDir)
            && is_shared_with_data_volume(
                Path::new("/"),
                Path::new("/System/Volumes/Data"),
                &rest[3..],
            )
        {
            3
        } else {
            return Some([Component::RootDir].iter().chain(rest).collect());
        };
        rest = rest.get(skipped..).unwrap_or_default();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn usual_path_spelling(path: &Path) -> Option<PathBuf> {
    Some(path.to_path_buf())
}

pub fn resolve_path_for_policy_strict(path: &Path) -> Option<PathBuf> {
    let mut current = usual_path_spelling(path)?;
    for _ in 0..=MAX_POLICY_SYMLINK_HOPS {
        let resolved = resolve_path_with_hops_strict(&current, 0)?;
        current = usual_path_spelling(&resolved)?;
        if current == resolved {
            return Some(resolved);
        }
    }
    None
}

pub fn resolve_path_for_policy(path: &Path) -> String {
    resolve_path_for_policy_strict(path)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "..".to_string())
}

fn resolve_path_with_hops_strict(path: &Path, depth: usize) -> Option<PathBuf> {
    if let Ok(canon) = fs::canonicalize(path) {
        return Some(canon);
    }
    let mut current = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => current.push(p.as_os_str()),
            Component::RootDir => current.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(canon) = fs::canonicalize(&current) {
                    current = canon;
                }
                match current.components().next_back() {
                    Some(Component::Normal(_)) => {
                        current.pop();
                    }
                    Some(Component::RootDir | Component::Prefix(_)) => {}
                    None | Some(Component::ParentDir | Component::CurDir) => {
                        current.push(Component::ParentDir);
                    }
                }
            }
            Component::Normal(seg) => {
                current.push(seg);
                if let Ok(canon) = fs::canonicalize(&current) {
                    current = canon;
                } else if let Ok(meta) = fs::symlink_metadata(&current)
                    && meta.file_type().is_symlink()
                {
                    if depth >= MAX_POLICY_SYMLINK_HOPS {
                        return None;
                    }
                    let link_target = fs::read_link(&current).ok()?;
                    let next = if link_target.is_absolute() {
                        link_target
                    } else {
                        current
                            .parent()
                            .unwrap_or_else(|| Path::new("/"))
                            .join(link_target)
                    };
                    current = resolve_path_with_hops_strict(&next, depth + 1)?;
                }
            }
        }
    }
    Some(current)
}

fn push_unique_dir(dirs: &mut Vec<String>, candidate: String) {
    let norm = normalize_slash_path(&candidate);
    if !norm.is_empty() && norm != "/" && !dirs.contains(&norm) {
        dirs.push(norm);
    }
}

pub fn collect_protected_login_dirs_with_env(
    data_dir: Option<&Path>,
    home: Option<&str>,
    provider_home_env_values: &[(&str, bool)],
) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(home_raw) = home.map(str::trim).filter(|s| !s.is_empty()) {
        let home_path = PathBuf::from(home_raw);
        for rel in [".claude", ".codex"] {
            push_unique_dir(&mut dirs, resolve_path_for_policy(&home_path.join(rel)));
        }
        let resolved_home = resolve_path_for_policy(&home_path);
        push_unique_dir(
            &mut dirs,
            join_normalized_path(&resolved_home, ".gemini/antigravity-cli"),
        );
        push_unique_dir(
            &mut dirs,
            resolve_path_for_policy(&home_path.join(".gemini/antigravity-cli")),
        );
    }
    for (raw_val, probe_fs) in provider_home_env_values {
        let trimmed = raw_val.trim();
        if trimmed.is_empty() {
            continue;
        }
        if *probe_fs {
            push_unique_dir(&mut dirs, resolve_path_for_policy(Path::new(trimmed)));
        } else {
            let lex = normalize_lexical_path(Path::new(trimmed));
            if cfg!(target_os = "macos")
                && let Some(rest) = lex.strip_prefix("/var/")
            {
                push_unique_dir(&mut dirs, format!("/private/var/{rest}"));
            }
            push_unique_dir(&mut dirs, lex);
        }
    }
    if let Some(dd) = data_dir {
        push_unique_dir(&mut dirs, resolve_path_for_policy(&dd.join("vault")));
    }
    dirs
}

pub fn is_forbidden_config_filename(path: &str) -> bool {
    let norm = normalize_slash_path(path);
    let Some(file_name) = norm.rsplit('/').next().filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = fold_path_case(file_name);
    if FORBIDDEN_CONFIG_FILENAMES.contains(&lower.as_str()) || lower.starts_with(".env.") {
        return true;
    }
    FORBIDDEN_CONFIG_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub fn is_protected_config_write_target(input: &ConfigWritePolicyInput<'_>) -> bool {
    let norm_rel = normalize_slash_path(input.normalized_rel);
    let norm_target = normalize_slash_path(input.resolved_target);
    if norm_rel.is_empty() || norm_target.is_empty() {
        return true;
    }
    if is_forbidden_config_filename(&norm_rel) || is_forbidden_config_filename(&norm_target) {
        return true;
    }
    if is_protected_write_target(&norm_rel, &[]) {
        return true;
    }
    let target_folded = fold_path_case(&norm_target);
    let norm_data = normalize_slash_path(input.resolved_data_dir);
    let data_folded = fold_path_case(&norm_data);
    let vault_folded = fold_path_case(&join_normalized_path(&norm_data, "vault"));
    if path_equals_or_under_folded(&target_folded, &vault_folded) {
        return true;
    }

    let is_allowed_agentflow_instructions = input.root == ConfigWriteRoot::Agentflow
        && norm_rel == AGENTFLOW_INSTRUCTIONS_FILE
        && (target_folded
            == fold_path_case(&join_normalized_path(
                input.resolved_base_dir,
                &format!(".agent-flow/{AGENTFLOW_INSTRUCTIONS_FILE}"),
            ))
            || target_folded
                == fold_path_case(&join_normalized_path(
                    &norm_data,
                    AGENTFLOW_INSTRUCTIONS_FILE,
                )));

    if path_equals_or_under_folded(&target_folded, &data_folded)
        && !is_allowed_agentflow_instructions
    {
        return true;
    }

    let resolve_home_provider_dir = |home_dir: &str, rel: &str| -> String {
        if rel == ".gemini/antigravity-cli" {
            fold_path_case(&join_normalized_path(home_dir, rel))
        } else {
            fold_path_case(&normalize_slash_path(&resolve_path_for_policy(
                &PathBuf::from(home_dir).join(rel),
            )))
        }
    };

    let allowed_login_dir_folded: Option<String> = match input.root {
        ConfigWriteRoot::Project | ConfigWriteRoot::Agentflow => None,
        ConfigWriteRoot::Claude => input
            .resolved_home_dir
            .map(|h| resolve_home_provider_dir(h, ".claude")),
        ConfigWriteRoot::Codex => input
            .resolved_home_dir
            .map(|h| resolve_home_provider_dir(h, ".codex")),
        ConfigWriteRoot::Agy => input
            .resolved_home_dir
            .map(|h| resolve_home_provider_dir(h, ".gemini/antigravity-cli")),
        ConfigWriteRoot::AutoMemory => {
            let base_folded = fold_path_case(&normalize_slash_path(input.resolved_base_dir));
            input.resolved_home_dir.and_then(|h| {
                let claude_dir = resolve_home_provider_dir(h, ".claude");
                if path_strictly_under_folded(&target_folded, &base_folded)
                    && path_strictly_under_folded(&target_folded, &claude_dir)
                {
                    Some(claude_dir)
                } else {
                    None
                }
            })
        }
        ConfigWriteRoot::Home => input.resolved_home_dir.and_then(|h| {
            if let Some(root) = native_home_config_root(&norm_rel) {
                return (target_folded == fold_path_case(&join_normalized_path(h, &norm_rel)))
                    .then(|| fold_path_case(&join_normalized_path(h, root)));
            }
            HOME_CONFIG_ALLOWED_PREFIXES
                .iter()
                .find(|prefix| norm_rel.starts_with(*prefix))
                .map(|prefix| resolve_home_provider_dir(h, prefix.trim_end_matches('/')))
        }),
    };

    let non_exempt_login_dirs: Vec<String> = input
        .protected_login_dirs
        .iter()
        .filter(|dir| {
            let dir_folded = fold_path_case(&normalize_slash_path(dir));
            !allowed_login_dir_folded.as_deref().is_some_and(|allowed| {
                allowed == dir_folded && path_strictly_under_folded(&target_folded, allowed)
            })
        })
        .cloned()
        .collect();

    is_protected_write_target_allowing_agent_flow(
        &norm_target,
        &non_exempt_login_dirs,
        is_allowed_agentflow_instructions,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_write_policy_centralizes_allowed_roots_and_blocks_protected_targets() {
        let login_dirs = collect_protected_login_dirs_with_env(
            Some(Path::new("/policy-test-root/data")),
            Some("/policy-test-root/home"),
            &[
                ("/policy-test-root/custom-claude", true),
                ("/policy-test-root/custom-codex", true),
                ("/policy-test-root/custom-agy", false),
            ],
        );
        assert!(login_dirs.iter().any(|d| d.ends_with("/.claude")));
        assert!(login_dirs.iter().any(|d| d.ends_with("/.codex")));
        assert!(
            login_dirs
                .iter()
                .any(|d| d.ends_with("/.gemini/antigravity-cli"))
        );
        assert!(
            login_dirs
                .iter()
                .any(|d| d == "/policy-test-root/custom-agy")
        );
        assert!(login_dirs.iter().any(|d| d.ends_with("/vault")));

        assert!(!is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Agentflow,
            resolved_base_dir: "/policy-test-root/repo",
            normalized_rel: "INSTRUCTIONS.md",
            resolved_target: "/policy-test-root/repo/.agent-flow/INSTRUCTIONS.md",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(!is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Agentflow,
            resolved_base_dir: "/policy-test-root/data",
            normalized_rel: "INSTRUCTIONS.md",
            resolved_target: "/policy-test-root/data/INSTRUCTIONS.md",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Project,
            resolved_base_dir: "/policy-test-root/repo",
            normalized_rel: ".agent-flow/INSTRUCTIONS.md",
            resolved_target: "/policy-test-root/repo/.agent-flow/INSTRUCTIONS.md",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Project,
            resolved_base_dir: "/policy-test-root/repo",
            normalized_rel: ".git/config",
            resolved_target: "/policy-test-root/repo/.git/config",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(!is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Claude,
            resolved_base_dir: "/policy-test-root/home/.claude",
            normalized_rel: "CLAUDE.md",
            resolved_target: "/policy-test-root/home/.claude/CLAUDE.md",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Claude,
            resolved_base_dir: "/policy-test-root/home/.claude",
            normalized_rel: ".credentials.json",
            resolved_target: "/policy-test-root/home/.claude/.credentials.json",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Home,
            resolved_base_dir: "/policy-test-root/home",
            normalized_rel: ".claude/escape",
            resolved_target: "/policy-test-root/home/.codex/config.toml",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Project,
            resolved_base_dir: "/policy-test-root/repo",
            normalized_rel: "escape",
            resolved_target: "/policy-test-root/custom-agy/settings.json",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_write_target(
            "/policy-test-root/HOME/ÜBER/secret",
            &["/policy-test-root/home/über".to_string()],
        ));
        assert!(is_allowed_home_config_relative_path(".claude/CLAUDE.md"));
        assert!(is_allowed_home_config_relative_path(".codex/config.toml"));
        assert!(is_allowed_home_config_relative_path(
            ".gemini/antigravity-cli/settings.json"
        ));
        assert!(is_allowed_home_config_relative_path(
            ".gemini/config/skills/agy-plan/SKILL.md"
        ));
        assert!(!is_allowed_home_config_relative_path(
            ".gemini/config/settings.json"
        ));
        assert!(!is_allowed_home_config_relative_path(
            ".gemini/config/secrets.json"
        ));
        assert!(!is_allowed_home_config_relative_path(
            ".gemini/config/skills"
        ));
        assert!(is_allowed_home_config_relative_path(".agents/rules.md"));
        assert!(!is_allowed_home_config_relative_path(".ssh/config"));
        assert!(!is_allowed_home_config_relative_path(".claude"));
        assert!(is_forbidden_provider_history_rel_path("history.jsonl"));
        assert!(is_forbidden_provider_history_rel_path("history.jsonl/."));
        assert!(is_forbidden_provider_history_rel_path("./HISTORY.JSONL"));
        assert!(is_forbidden_provider_history_rel_path(
            "hi\u{017f}tory.jsonl"
        ));
        assert!(is_forbidden_provider_history_rel_path("log/cli.log"));
        assert!(is_forbidden_provider_history_rel_path(
            "log\u{017f}/session.log"
        ));
        assert!(is_forbidden_provider_history_rel_path("logs/agent.log"));
        assert!(is_forbidden_provider_history_rel_path("brain/state.json"));
        assert!(is_forbidden_provider_history_rel_path("sessions/s1.json"));
        assert!(is_forbidden_provider_history_rel_path(
            "\u{017f}essions/s1.json"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "conversations/c1.db"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "transcripts/t1.json"
        ));
        assert!(is_forbidden_provider_history_rel_path("projects/p1/a.json"));
        assert!(is_forbidden_provider_history_rel_path(
            "project\u{017f}/p1/a.json"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "skills/my-skill/custom.jsonl"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "skills/my-skill/custom.jsonl/."
        ));
        assert!(is_forbidden_provider_history_rel_path("state_5.sqlite"));
        assert!(is_forbidden_provider_history_rel_path("state_5.sqlite-wal"));
        assert!(is_forbidden_provider_history_rel_path("queue_1.sqlite-shm"));
        assert!(is_forbidden_provider_history_rel_path("logs_2.sqlite/."));
        assert!(is_forbidden_provider_history_rel_path(
            "memories_v2_1.sqlite.bak"
        ));
        assert!(is_forbidden_provider_history_rel_path("app.sqlite3-wal"));
        assert!(is_forbidden_provider_history_rel_path("worktrees.db-shm"));
        assert!(is_forbidden_provider_history_rel_path("daemon.log"));
        assert!(is_forbidden_provider_history_rel_path("daemon.log.bak"));
        assert!(is_forbidden_provider_history_rel_path(
            "app-server-daemon/daemon.stderr.log.previous"
        ));
        assert!(is_forbidden_provider_history_rel_path("cli.log.1"));
        assert!(is_forbidden_provider_history_rel_path(
            "daemon.log.2026-01-01"
        ));
        assert!(is_forbidden_provider_history_rel_path("history.jsonl.1"));
        assert!(is_forbidden_provider_history_rel_path(
            "history.jsonl.bak-170000"
        ));
        assert!(is_forbidden_provider_history_rel_path("history.jsonl.gz"));
        assert!(is_forbidden_provider_history_rel_path(
            ".codex-global-state.json"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            ".codex-global-state.json.bak"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            ".codex-global-state.json-123"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            ".codex-global-state.json~"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "attachments/u1/pasted.txt"
        ));
        assert!(is_forbidden_provider_history_rel_path("uploads/u1/img.png"));
        assert!(is_forbidden_provider_history_rel_path(
            "active_se\u{00df}ions.json"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "se\u{00df}ions/x.json"
        ));
        assert!(is_forbidden_provider_history_rel_path(
            "hi\u{fb06}ory.jsonl"
        ));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/x/scripts/schema.db.ts"
        ));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/x/scripts/schema.db.rs"
        ));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/x/schema.db.json"
        ));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/x/notes.db.md"
        ));
        assert!(!is_forbidden_provider_history_rel_path("settings.json"));
        assert!(!is_forbidden_provider_history_rel_path("config.toml"));
        assert!(!is_forbidden_provider_history_rel_path("mcp_config.json"));
        assert!(!is_forbidden_provider_history_rel_path("CLAUDE.md"));
        assert!(!is_forbidden_provider_history_rel_path("AGENTS.md"));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/my-skill/SKILL.md"
        ));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/sqlite-tips/README.md"
        ));
        assert!(!is_forbidden_provider_history_rel_path(
            "skills/my-skill/references/logs/note.md"
        ));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Agentflow,
            resolved_base_dir: "/policy-test-root/repo/.git",
            normalized_rel: "INSTRUCTIONS.md",
            resolved_target: "/policy-test-root/repo/.git/.agent-flow/INSTRUCTIONS.md",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
        assert!(is_protected_config_write_target(&ConfigWritePolicyInput {
            root: ConfigWriteRoot::Agentflow,
            resolved_base_dir: "/policy-test-root/home/.claude",
            normalized_rel: "INSTRUCTIONS.md",
            resolved_target: "/policy-test-root/home/.claude/.agent-flow/INSTRUCTIONS.md",
            resolved_data_dir: "/policy-test-root/data",
            resolved_home_dir: Some("/policy-test-root/home"),
            protected_login_dirs: &login_dirs,
        }));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_root_link_into_the_data_volume_is_not_a_shared_folder() {
        let base = std::env::temp_dir().join(format!("af-data-volume-link-{}", std::process::id()));
        let (root, data) = (base.join("root"), base.join("data"));
        fs::create_dir_all(&root).expect("create root");
        fs::create_dir_all(data.join("work/repo")).expect("create data folder");
        std::os::unix::fs::symlink(data.join("work"), root.join("work")).expect("symlink");
        let parts: Vec<Component<'_>> = Path::new("work/repo").components().collect();
        let linked = is_shared_with_data_volume(&root, &data, &parts);
        let same = is_shared_with_data_volume(&data, &data, &parts);
        let _ = fs::remove_dir_all(&base);
        assert_eq!((linked, same), (false, true));
    }

    #[test]
    fn policy_autonomy_explanation_wire_shapes_roundtrip() {
        for (level, wire) in [
            (AutonomyLevel::ReadOnly, "read_only"),
            (AutonomyLevel::Supervised, "supervised"),
            (AutonomyLevel::WorkspaceAuto, "auto"),
            (AutonomyLevel::Full, "full"),
        ] {
            let mapped = PolicyAutonomyLevel::from(level);
            assert_eq!(mapped.as_str(), wire);
            assert_eq!(AutonomyLevel::from(mapped), level);
            let encoded = serde_json::to_value(mapped).expect("serialize level");
            assert_eq!(encoded, serde_json::json!(wire));
            let decoded: PolicyAutonomyLevel =
                serde_json::from_value(encoded).expect("deserialize level");
            assert_eq!(decoded, mapped);
        }
        for (source, wire) in [
            (PolicyAutonomySource::Request, "request"),
            (PolicyAutonomySource::ProjectOverride, "project_override"),
            (PolicyAutonomySource::GlobalDefault, "global_default"),
            (PolicyAutonomySource::RoleDefault, "role_default"),
            (
                PolicyAutonomySource::AutomationApproved,
                "automation_approved",
            ),
            (PolicyAutonomySource::SurfaceDefault, "surface_default"),
        ] {
            assert_eq!(source.as_str(), wire);
            let encoded = serde_json::to_value(source).expect("serialize source");
            assert_eq!(encoded, serde_json::json!(wire));
            let decoded: PolicyAutonomySource =
                serde_json::from_value(encoded).expect("deserialize source");
            assert_eq!(decoded, source);
        }
        for (reason, wire) in [
            (PolicyAutonomyRestrictionReason::PlanMode, "plan_mode"),
            (
                PolicyAutonomyRestrictionReason::RoleReadOnly,
                "role_read_only",
            ),
            (PolicyAutonomyRestrictionReason::OwnerCap, "owner_cap"),
            (
                PolicyAutonomyRestrictionReason::UnattendedCap,
                "unattended_cap",
            ),
            (PolicyAutonomyRestrictionReason::BlackboxCap, "blackbox_cap"),
            (PolicyAutonomyRestrictionReason::ParentCap, "parent_cap"),
            (
                PolicyAutonomyRestrictionReason::NonOwnerGrant,
                "non_owner_grant",
            ),
        ] {
            assert_eq!(reason.as_str(), wire);
            let restriction = PolicyAutonomyRestriction {
                reason,
                cap: PolicyAutonomyLevel::Supervised,
            };
            let encoded = serde_json::to_value(restriction).expect("serialize restriction");
            assert_eq!(
                encoded,
                serde_json::json!({ "reason": wire, "cap": "supervised" })
            );
            let decoded: PolicyAutonomyRestriction =
                serde_json::from_value(encoded).expect("deserialize restriction");
            assert_eq!(decoded, restriction);
        }
    }
}
