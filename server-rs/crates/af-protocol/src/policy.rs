use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::host_mode::HostMode;
use crate::{policy_scalars, swarm_scalars};

const PROTECTED_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws"];
const ALWAYS_FORBIDDEN_CONFIG_DIR_SEGMENTS: &[&str] = &[".git", ".ssh", ".aws"];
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

pub const STANDARD_PROVIDER_HOME_ENV_VARS: &[(&str, bool)] = &[
    ("CLAUDE_CONFIG_DIR", true),
    ("CODEX_HOME", true),
    ("AGY_HOME", false),
];

const HOME_CONFIG_ALLOWED_PREFIXES: &[&str] = &[
    ".claude/",
    ".codex/",
    ".gemini/antigravity-cli/",
    ".agents/",
];

const AGENTFLOW_INSTRUCTIONS_FILE: &str = "INSTRUCTIONS.md";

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyDenyReason {
    HostBootHold,
    EstopActive,
    ScopePaused,
    ProjectPaused,
    ProviderDisabled,
    ModelNotAllowed,
    AccountUnavailable,
    ProtectedPath,
}

impl PolicyDenyReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostBootHold => "host_boot_hold",
            Self::EstopActive => "estop_active",
            Self::ScopePaused => "scope_paused",
            Self::ProjectPaused => "project_paused",
            Self::ProviderDisabled => "provider_disabled",
            Self::ModelNotAllowed => "model_not_allowed",
            Self::AccountUnavailable => "account_unavailable",
            Self::ProtectedPath => "protected_path",
        }
    }

    pub const fn http_status(self) -> Option<u16> {
        match self {
            Self::EstopActive | Self::ProtectedPath => Some(403),
            Self::HostBootHold
            | Self::ScopePaused
            | Self::ProjectPaused
            | Self::ProviderDisabled
            | Self::ModelNotAllowed => Some(409),
            Self::AccountUnavailable => None,
        }
    }

    pub const fn is_stop_reason(self) -> bool {
        matches!(
            self,
            Self::HostBootHold | Self::EstopActive | Self::ScopePaused | Self::ProjectPaused
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopSweepDecision {
    Interrupt,
    Leave,
}

pub const fn stop_sweep(estop: bool, af_bound: bool) -> StopSweepDecision {
    if !estop || af_bound {
        StopSweepDecision::Leave
    } else {
        StopSweepDecision::Interrupt
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepApprovalDecision {
    Advance,
    Reject,
}

impl StepApprovalDecision {
    pub const fn advances(self) -> bool {
        matches!(self, Self::Advance)
    }

    pub const fn step_status(self) -> &'static str {
        match self {
            Self::Advance => "succeeded",
            Self::Reject => "rejected",
        }
    }
}

pub const fn step_approval_decision(approved: bool) -> StepApprovalDecision {
    if policy_scalars::approval_advances(!approved) != 0 {
        StepApprovalDecision::Advance
    } else {
        StepApprovalDecision::Reject
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyLevel {
    ReadOnly = 0,
    Supervised = swarm_scalars::SUPERVISED as isize,
    WorkspaceAuto = policy_scalars::WORKSPACE_AUTO as isize,
    Full = 3,
}

impl AutonomyLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Supervised => "supervised",
            Self::WorkspaceAuto => "auto",
            Self::Full => "full",
        }
    }

    pub const fn rank(self) -> u8 {
        self as u8
    }

    pub fn from_str_lossy(raw: Option<&str>) -> Option<Self> {
        let trimmed = raw?.trim();
        if trimmed.eq_ignore_ascii_case("read_only")
            || trimmed.eq_ignore_ascii_case("readonly")
            || trimmed.eq_ignore_ascii_case("read-only")
        {
            Some(Self::ReadOnly)
        } else if trimmed.eq_ignore_ascii_case("supervised") {
            Some(Self::Supervised)
        } else if trimmed.eq_ignore_ascii_case("auto")
            || trimmed.eq_ignore_ascii_case("workspace_auto")
        {
            Some(Self::WorkspaceAuto)
        } else if trimmed.eq_ignore_ascii_case("full") {
            Some(Self::Full)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElevationGrant {
    Absent,
    RequestBody,
    MobileStandard,
    BotOrSessionToken,
    Owner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAskPolicy {
    Owner,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopInput {
    pub host_mode: HostMode,
    pub estop: bool,
    pub scope_paused: bool,
    pub project_paused: bool,
}

impl Default for StopInput {
    fn default() -> Self {
        Self {
            host_mode: HostMode::Normal,
            estop: false,
            scope_paused: false,
            project_paused: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistEntry {
    pub provider: String,
    pub model: String,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCandidate {
    pub account: String,
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelResolutionInput {
    pub provider: String,
    pub requested_model: Option<String>,
    pub default_model: Option<String>,
    pub requested_account: AccountCandidate,
    pub backup_switch_enabled: bool,
    pub backup_accounts: Vec<AccountCandidate>,
    pub allowlist: Vec<AllowlistEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedModel {
    pub provider: String,
    pub model: String,
    pub account: String,
    pub used_backup: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedPathInput {
    pub resolved_write_targets: Vec<String>,
    pub protected_login_dirs: Vec<String>,
    #[serde(default)]
    pub resolution_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutonomyInput {
    pub requested: AutonomyLevel,
    pub owner_cap: AutonomyLevel,
    pub unattended_cap: AutonomyLevel,
    pub shape_cap: AutonomyLevel,
    pub parent_cap: AutonomyLevel,
    pub grant: ElevationGrant,
    pub attended: bool,
    pub is_blackbox: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PolicyModelTarget {
    Provider(ModelResolutionInput),
    AfPinned {
        provider: Option<String>,
        model: Option<ModelResolutionInput>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyInput {
    pub stop: StopInput,
    pub disabled_providers: Vec<String>,
    pub target: PolicyModelTarget,
    pub protected_paths: ProtectedPathInput,
    pub autonomy: AutonomyInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PolicyDecision {
    Deny(PolicyDenyReason),
    Allow {
        resolved_model: Option<ResolvedModel>,
        autonomy: AutonomyLevel,
        ask: ApprovalAskPolicy,
    },
}

pub fn normalize_provider_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("claude-code") {
        "claude".to_string()
    } else if trimmed.eq_ignore_ascii_case("antigravity") {
        "agy".to_string()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

pub fn stop_decision(input: &StopInput) -> Option<PolicyDenyReason> {
    let normal = input.host_mode == HostMode::Normal;
    if policy_scalars::policy_access(
        normal,
        input.estop,
        input.scope_paused,
        input.project_paused,
        false,
    ) != 0
    {
        return None;
    }
    Some(if !normal {
        PolicyDenyReason::HostBootHold
    } else if input.estop {
        PolicyDenyReason::EstopActive
    } else if input.scope_paused {
        PolicyDenyReason::ScopePaused
    } else {
        PolicyDenyReason::ProjectPaused
    })
}

pub fn provider_decision(
    requested_provider: &str,
    disabled_providers: &[String],
) -> Result<String, PolicyDenyReason> {
    let norm = normalize_provider_key(requested_provider);
    let disabled = norm.is_empty()
        || disabled_providers
            .iter()
            .any(|entry| normalize_provider_key(entry) == norm);
    if policy_scalars::policy_access(true, false, false, false, disabled) == 0 {
        return Err(PolicyDenyReason::ProviderDisabled);
    }
    Ok(norm)
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn allowlist_has_pair(allowlist: &[AllowlistEntry], provider: &str, model: &str) -> bool {
    allowlist.iter().any(|entry| {
        normalize_provider_key(&entry.provider) == provider && entry.model.trim() == model
    })
}

fn allowlist_has_triple(
    allowlist: &[AllowlistEntry],
    provider: &str,
    model: &str,
    account: &str,
) -> bool {
    allowlist.iter().any(|entry| {
        normalize_provider_key(&entry.provider) == provider
            && entry.model.trim() == model
            && entry.account.trim() == account
    })
}

pub fn resolve_model(input: &ModelResolutionInput) -> Result<ResolvedModel, PolicyDenyReason> {
    let provider = normalize_provider_key(&input.provider);
    if provider.is_empty() {
        return Err(PolicyDenyReason::ModelNotAllowed);
    }
    let Some(model) = non_empty_trimmed(input.requested_model.as_deref())
        .or_else(|| non_empty_trimmed(input.default_model.as_deref()))
    else {
        return Err(PolicyDenyReason::ModelNotAllowed);
    };
    if !allowlist_has_pair(&input.allowlist, &provider, model) {
        return Err(PolicyDenyReason::ModelNotAllowed);
    }
    let requested_account = input.requested_account.account.trim();
    if input.requested_account.ready {
        if !requested_account.is_empty()
            && allowlist_has_triple(&input.allowlist, &provider, model, requested_account)
        {
            return Ok(ResolvedModel {
                provider,
                model: model.to_string(),
                account: requested_account.to_string(),
                used_backup: false,
            });
        }
        return Err(PolicyDenyReason::ModelNotAllowed);
    }
    if input.backup_switch_enabled {
        for candidate in &input.backup_accounts {
            let candidate_account = candidate.account.trim();
            if candidate.ready
                && !candidate_account.is_empty()
                && allowlist_has_triple(&input.allowlist, &provider, model, candidate_account)
            {
                return Ok(ResolvedModel {
                    provider,
                    model: model.to_string(),
                    account: candidate_account.to_string(),
                    used_backup: true,
                });
            }
        }
    }
    Err(PolicyDenyReason::AccountUnavailable)
}

fn normalize_slash_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    if trimmed.is_empty() && replaced.starts_with('/') {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn fold_path_case(raw: &str) -> String {
    raw.to_lowercase()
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

fn path_equals_or_under_folded(target_folded: &str, dir_folded: &str) -> bool {
    if dir_folded.is_empty() || dir_folded == "/" {
        return false;
    }
    if target_folded == dir_folded {
        return true;
    }
    target_folded
        .strip_prefix(dir_folded)
        .is_some_and(|rest| rest.starts_with('/'))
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

pub fn resolve_path_for_policy_strict(path: &Path) -> Option<PathBuf> {
    resolve_path_with_hops_strict(path, 0)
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

pub fn collect_protected_login_dirs_from_env(
    data_dir: Option<&Path>,
    home: Option<&str>,
    env_vars: &[(&str, bool)],
) -> Vec<String> {
    let owned: Vec<(String, bool)> = env_vars
        .iter()
        .filter_map(|(key, probe_fs)| {
            std::env::var(key)
                .ok()
                .map(|val| val.trim().to_string())
                .filter(|val| !val.is_empty())
                .map(|val| (val, *probe_fs))
        })
        .collect();
    let refs: Vec<(&str, bool)> = owned
        .iter()
        .map(|(val, probe_fs)| (val.as_str(), *probe_fs))
        .collect();
    collect_protected_login_dirs_with_env(data_dir, home, &refs)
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

pub fn is_protected_write_target(path: &str, protected_login_dirs: &[String]) -> bool {
    let norm = normalize_slash_path(path);
    if norm.is_empty() {
        return false;
    }
    for segment in norm.split('/') {
        if segment == ".." {
            return true;
        }
        let seg_lower = fold_path_case(segment);
        if PROTECTED_DIR_SEGMENTS
            .iter()
            .any(|protected| seg_lower == *protected)
        {
            return true;
        }
    }
    let norm_lower = fold_path_case(&norm);
    for dir in protected_login_dirs {
        let norm_dir = normalize_slash_path(dir);
        let dir_lower = fold_path_case(&norm_dir);
        if path_equals_or_under_folded(&norm_lower, &dir_lower) {
            return true;
        }
    }
    false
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
    for candidate in [&norm_rel, &norm_target] {
        for segment in candidate.split('/') {
            if segment == ".." {
                return true;
            }
            let seg_lower = fold_path_case(segment);
            if ALWAYS_FORBIDDEN_CONFIG_DIR_SEGMENTS
                .iter()
                .any(|protected| seg_lower == *protected)
            {
                return true;
            }
        }
    }
    let target_folded = fold_path_case(&norm_target);
    let norm_data = normalize_slash_path(input.resolved_data_dir);
    let data_folded = fold_path_case(&norm_data);
    let vault_folded = fold_path_case(&join_normalized_path(&norm_data, "vault"));
    if path_equals_or_under_folded(&target_folded, &vault_folded) {
        return true;
    }

    let target_has_agent_flow = norm_target
        .split('/')
        .any(|seg| fold_path_case(seg) == ".agent-flow")
        || norm_rel
            .split('/')
            .any(|seg| fold_path_case(seg) == ".agent-flow");
    let target_in_data_dir = path_equals_or_under_folded(&target_folded, &data_folded);
    if target_has_agent_flow || target_in_data_dir {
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
        if !is_allowed_agentflow_instructions {
            return true;
        }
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
            HOME_CONFIG_ALLOWED_PREFIXES
                .iter()
                .find(|prefix| norm_rel.starts_with(*prefix))
                .map(|prefix| resolve_home_provider_dir(h, prefix.trim_end_matches('/')))
        }),
    };

    for dir in input.protected_login_dirs {
        let dir_folded = fold_path_case(&normalize_slash_path(dir));
        if !path_equals_or_under_folded(&target_folded, &dir_folded) {
            continue;
        }
        let exempted = allowed_login_dir_folded.as_deref().is_some_and(|allowed| {
            allowed == dir_folded && path_strictly_under_folded(&target_folded, allowed)
        });
        if !exempted {
            return true;
        }
    }
    false
}

pub fn has_protected_write_target(input: &ProtectedPathInput) -> bool {
    input.resolution_failed
        || input
            .resolved_write_targets
            .iter()
            .any(|target| is_protected_write_target(target, &input.protected_login_dirs))
}

pub fn effective_autonomy(input: &AutonomyInput) -> (AutonomyLevel, ApprovalAskPolicy) {
    let ceiling = policy_scalars::execution_ceiling(
        input.owner_cap.rank(),
        input.unattended_cap.rank(),
        input.attended,
        input.is_blackbox,
    );
    let rank = policy_scalars::effective_autonomy_rank(
        input.requested.rank(),
        input.shape_cap.rank(),
        ceiling,
        input.parent_cap.rank(),
        input.grant == ElevationGrant::Owner,
    );
    let level = match rank {
        n if n == AutonomyLevel::Full.rank() => AutonomyLevel::Full,
        n if n == AutonomyLevel::WorkspaceAuto.rank() => AutonomyLevel::WorkspaceAuto,
        swarm_scalars::SUPERVISED => AutonomyLevel::Supervised,
        _ => AutonomyLevel::ReadOnly,
    };
    let ask = if input.attended {
        ApprovalAskPolicy::Owner
    } else {
        ApprovalAskPolicy::Reject
    };
    (level, ask)
}

pub fn effective_policy(input: &PolicyInput) -> PolicyDecision {
    if let Some(reason) = stop_decision(&input.stop) {
        return PolicyDecision::Deny(reason);
    }
    let resolved_model = match &input.target {
        PolicyModelTarget::Provider(model_input) => {
            if let Err(reason) = provider_decision(&model_input.provider, &input.disabled_providers)
            {
                return PolicyDecision::Deny(reason);
            }
            match resolve_model(model_input) {
                Ok(resolved) => Some(resolved),
                Err(reason) => return PolicyDecision::Deny(reason),
            }
        }
        PolicyModelTarget::AfPinned { provider, model } => {
            if let Some(req_provider) = provider.as_deref()
                && let Err(reason) = provider_decision(req_provider, &input.disabled_providers)
            {
                return PolicyDecision::Deny(reason);
            }
            if let Some(model_input) = model {
                if let Err(reason) =
                    provider_decision(&model_input.provider, &input.disabled_providers)
                {
                    return PolicyDecision::Deny(reason);
                }
                match resolve_model(model_input) {
                    Ok(resolved) => Some(resolved),
                    Err(reason) => return PolicyDecision::Deny(reason),
                }
            } else {
                None
            }
        }
    };
    if has_protected_write_target(&input.protected_paths) {
        return PolicyDecision::Deny(PolicyDenyReason::ProtectedPath);
    }
    let (autonomy, ask) = effective_autonomy(&input.autonomy);
    PolicyDecision::Allow {
        resolved_model,
        autonomy,
        ask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_allowlist() -> Vec<AllowlistEntry> {
        vec![
            AllowlistEntry {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-primary".to_string(),
            },
            AllowlistEntry {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-backup".to_string(),
            },
        ]
    }

    fn sample_model_input() -> ModelResolutionInput {
        ModelResolutionInput {
            provider: "claude".to_string(),
            requested_model: Some("claude-sonnet-4-6".to_string()),
            default_model: None,
            requested_account: AccountCandidate {
                account: "acct-primary".to_string(),
                ready: true,
            },
            backup_switch_enabled: true,
            backup_accounts: vec![AccountCandidate {
                account: "acct-backup".to_string(),
                ready: true,
            }],
            allowlist: sample_allowlist(),
        }
    }

    fn sample_autonomy_input() -> AutonomyInput {
        AutonomyInput {
            requested: AutonomyLevel::WorkspaceAuto,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Supervised,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        }
    }

    #[test]
    fn stop_decision_preserves_precedence_and_deny_codes() {
        let all_on = StopInput {
            host_mode: HostMode::BootHold,
            estop: true,
            scope_paused: true,
            project_paused: true,
        };
        assert_eq!(stop_decision(&all_on), Some(PolicyDenyReason::HostBootHold));
        assert_eq!(PolicyDenyReason::HostBootHold.as_str(), "host_boot_hold");
        assert_eq!(PolicyDenyReason::HostBootHold.http_status(), Some(409));

        let estop = StopInput {
            host_mode: HostMode::Normal,
            ..all_on
        };
        assert_eq!(stop_decision(&estop), Some(PolicyDenyReason::EstopActive));
        assert_eq!(PolicyDenyReason::EstopActive.as_str(), "estop_active");
        assert_eq!(PolicyDenyReason::EstopActive.http_status(), Some(403));
        assert_eq!(PolicyDenyReason::AccountUnavailable.http_status(), None);

        let scope = StopInput {
            estop: false,
            ..estop
        };
        assert_eq!(stop_decision(&scope), Some(PolicyDenyReason::ScopePaused));
        assert_eq!(PolicyDenyReason::ScopePaused.as_str(), "scope_paused");

        let project = StopInput {
            scope_paused: false,
            ..scope
        };
        assert_eq!(
            stop_decision(&project),
            Some(PolicyDenyReason::ProjectPaused)
        );
        assert_eq!(PolicyDenyReason::ProjectPaused.as_str(), "project_paused");

        let clear = StopInput::default();
        assert_eq!(stop_decision(&clear), None);

        assert!(PolicyDenyReason::HostBootHold.is_stop_reason());
        assert!(PolicyDenyReason::EstopActive.is_stop_reason());
        assert!(PolicyDenyReason::ScopePaused.is_stop_reason());
        assert!(PolicyDenyReason::ProjectPaused.is_stop_reason());
        assert!(!PolicyDenyReason::ProviderDisabled.is_stop_reason());
        assert!(!PolicyDenyReason::ModelNotAllowed.is_stop_reason());
        assert!(!PolicyDenyReason::AccountUnavailable.is_stop_reason());
        assert!(!PolicyDenyReason::ProtectedPath.is_stop_reason());

        assert_eq!(stop_sweep(false, false), StopSweepDecision::Leave);
        assert_eq!(stop_sweep(false, true), StopSweepDecision::Leave);
        assert_eq!(stop_sweep(true, true), StopSweepDecision::Leave);
        assert_eq!(stop_sweep(true, false), StopSweepDecision::Interrupt);
    }

    #[test]
    fn provider_decision_denies_disabled_without_fallback() {
        let disabled = vec!["codex".to_string(), "claude-code".to_string()];
        assert_eq!(
            provider_decision("claude", &disabled),
            Err(PolicyDenyReason::ProviderDisabled)
        );
        assert_eq!(
            provider_decision("CODEX", &disabled),
            Err(PolicyDenyReason::ProviderDisabled)
        );
        assert_eq!(
            provider_decision("antigravity", &disabled),
            Ok("agy".to_string())
        );
        assert_eq!(
            provider_decision("", &disabled),
            Err(PolicyDenyReason::ProviderDisabled)
        );
    }

    #[test]
    fn resolve_model_enforces_allowlist_default_fill_and_backup_opt_in() {
        let mut input = sample_model_input();
        assert_eq!(
            resolve_model(&input),
            Ok(ResolvedModel {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-primary".to_string(),
                used_backup: false,
            })
        );

        input.requested_model = None;
        input.default_model = Some("claude-sonnet-4-6".to_string());
        assert!(resolve_model(&input).is_ok());

        input.default_model = None;
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::ModelNotAllowed)
        );

        input.requested_model = Some("claude-opus-4-6".to_string());
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::ModelNotAllowed)
        );

        input.requested_model = Some("claude-sonnet-4-6".to_string());
        input.requested_account.ready = false;
        assert_eq!(
            resolve_model(&input),
            Ok(ResolvedModel {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-backup".to_string(),
                used_backup: true,
            })
        );

        input.backup_switch_enabled = false;
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::AccountUnavailable)
        );

        input.backup_switch_enabled = true;
        input.backup_accounts = vec![AccountCandidate {
            account: "acct-unlisted".to_string(),
            ready: true,
        }];
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::AccountUnavailable)
        );
    }

    #[test]
    fn protected_paths_detect_git_agent_flow_credentials_login_dirs_and_traversal() {
        let login_dirs = vec![
            "/Users/alice/.claude".to_string(),
            "/Users/alice/.codex".to_string(),
            "/Users/alice/.gemini/antigravity-cli".to_string(),
        ];
        assert!(is_protected_write_target("/repo/.git/config", &login_dirs));
        assert!(is_protected_write_target("/repo/.GIT/HEAD", &login_dirs));
        assert!(is_protected_write_target("/repo/.Git/Config", &login_dirs));
        assert!(is_protected_write_target(
            "/repo/a/../.git/config",
            &login_dirs
        ));
        assert!(is_protected_write_target("a/../.git/config", &login_dirs));
        assert!(is_protected_write_target(
            "/repo/.agent-flow/ledger.jsonl",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/repo/.Agent-Flow/state.json",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.ssh/id_ed25519",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.SSH/authorized_keys",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.aws/credentials",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.AWS/config",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.claude/.credentials.json",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.CLAUDE/settings.json",
            &login_dirs
        ));
        assert!(is_protected_write_target("/repo/../escape", &login_dirs));
        assert!(!is_protected_write_target("/repo/src/main.rs", &login_dirs));
        assert!(!is_protected_write_target("/repo/.gitignore", &login_dirs));
        assert!(!is_protected_write_target(
            "/repo/.github/workflows/ci.yml",
            &login_dirs
        ));
        assert!(!is_protected_write_target(
            "/Users/alice/.claude-notes/a.md",
            &login_dirs
        ));
    }

    #[test]
    fn step_approval_decision_blocks_rejection_and_advances_approval() {
        let rej = step_approval_decision(false);
        assert_eq!(rej, StepApprovalDecision::Reject);
        assert!(!rej.advances());
        assert_eq!(rej.step_status(), "rejected");

        let ok = step_approval_decision(true);
        assert_eq!(ok, StepApprovalDecision::Advance);
        assert!(ok.advances());
        assert_eq!(ok.step_status(), "succeeded");
    }

    #[test]
    fn effective_autonomy_clamps_all_layers_and_blackbox_cap() {
        let mut input = sample_autonomy_input();
        input.requested = AutonomyLevel::Full;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::Full, ApprovalAskPolicy::Owner)
        );

        input.is_blackbox = true;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::WorkspaceAuto, ApprovalAskPolicy::Owner)
        );

        input.is_blackbox = false;
        input.grant = ElevationGrant::RequestBody;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::Supervised, ApprovalAskPolicy::Owner)
        );

        input.grant = ElevationGrant::MobileStandard;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::Supervised, ApprovalAskPolicy::Owner)
        );

        input.grant = ElevationGrant::Owner;
        input.attended = false;
        input.unattended_cap = AutonomyLevel::ReadOnly;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::ReadOnly, ApprovalAskPolicy::Reject)
        );
    }

    #[test]
    fn effective_policy_follows_contract_order_and_af_pinned_rules() {
        let mut input = PolicyInput {
            stop: StopInput {
                host_mode: HostMode::Normal,
                estop: true,
                scope_paused: false,
                project_paused: false,
            },
            disabled_providers: vec!["claude".to_string()],
            target: PolicyModelTarget::Provider(sample_model_input()),
            protected_paths: ProtectedPathInput {
                resolved_write_targets: vec!["/repo/.git/config".to_string()],
                protected_login_dirs: Vec::new(),
                resolution_failed: false,
            },
            autonomy: sample_autonomy_input(),
        };
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::EstopActive)
        );

        input.stop.estop = false;
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::ProviderDisabled)
        );

        input.disabled_providers.clear();
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::ProtectedPath)
        );

        input.protected_paths.resolved_write_targets.clear();
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Allow {
                resolved_model: Some(ResolvedModel {
                    provider: "claude".to_string(),
                    model: "claude-sonnet-4-6".to_string(),
                    account: "acct-primary".to_string(),
                    used_backup: false,
                }),
                autonomy: AutonomyLevel::WorkspaceAuto,
                ask: ApprovalAskPolicy::Owner,
            }
        );

        let af_pinned = PolicyInput {
            stop: StopInput::default(),
            disabled_providers: vec!["codex".to_string()],
            target: PolicyModelTarget::AfPinned {
                provider: None,
                model: None,
            },
            protected_paths: ProtectedPathInput::default(),
            autonomy: sample_autonomy_input(),
        };
        assert_eq!(
            effective_policy(&af_pinned),
            PolicyDecision::Allow {
                resolved_model: None,
                autonomy: AutonomyLevel::WorkspaceAuto,
                ask: ApprovalAskPolicy::Owner,
            }
        );

        let af_pinned_disabled = PolicyInput {
            target: PolicyModelTarget::AfPinned {
                provider: Some("codex".to_string()),
                model: None,
            },
            ..af_pinned
        };
        assert_eq!(
            effective_policy(&af_pinned_disabled),
            PolicyDecision::Deny(PolicyDenyReason::ProviderDisabled)
        );
    }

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
    }
}
