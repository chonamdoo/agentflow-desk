use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use af_desk_db::write::{new_uuid, now_iso};
use af_protocol::policy::{fold_path_case, normalize_lexical_path, path_equals_or_under_folded};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::login_dirs::login_name_key;
use super::{ProviderDescriptor, SupportedProvider, registered_descriptors};

pub const RUNTIME_SETTINGS_FILE_NAME: &str = "provider-runtime-settings.json";
pub const RUNTIME_HOST_ID_FILE_NAME: &str = "runtime-host-id";
pub const MAX_EXTRA_ARGS: usize = 32;
pub const MAX_EXTRA_ARG_LEN: usize = 256;
pub const MAX_ENV_VARS: usize = 64;
pub const MAX_ENV_KEY_LEN: usize = 128;
pub const MAX_ENV_VALUE_LEN: usize = 2048;

pub const RESERVED_ENV_PREFIXES: &[&str] =
    &["AF_", "AFDESK_", "AGENT_FLOW_", "CODEDEN_", "LD_", "DYLD_"];

const SYSTEM_RESERVED_ENV_VARS: &[&str] = &[
    "CI",
    "DYLD_FRAMEWORK_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_NOSYSTEM",
    "HOME",
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "LOGNAME",
    "NODE_OPTIONS",
    "PATH",
    "PYTHONHOME",
    "PYTHONPATH",
    "RUBYOPT",
    "RUST_BACKTRACE",
    "SHELL",
    "SSH_AUTH_SOCK",
    "TEMP",
    "TERM",
    "TMP",
    "TMPDIR",
    "USER",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
];

const SECRET_ENV_SUBSTRINGS: &[&str] = &[
    "APIKEY",
    "AUTH",
    "BEARER",
    "COOKIE",
    "CREDENTIAL",
    "KEY",
    "PASSWD",
    "PASSWORD",
    "PRIVATE",
    "SECRET",
    "SESSION",
    "SIGNING",
    "TOKEN",
    "WEBHOOK",
];

const FORBIDDEN_COMMAND_CHARS: &[char] = &[';', '|', '&', '`', '$', '<', '>'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowedArgRule {
    Bool(&'static str),
    Enum(&'static str, &'static [&'static str]),
}

pub const fn allowed_arg_rules(provider: SupportedProvider) -> &'static [AllowedArgRule] {
    provider.runtime_safe_args()
}

static STORE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static HOST_ID_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn store_lock() -> &'static Mutex<()> {
    STORE_LOCK.get_or_init(|| Mutex::new(()))
}

fn host_id_lock() -> &'static Mutex<()> {
    HOST_ID_LOCK.get_or_init(|| Mutex::new(()))
}

fn write_private_atomic(path: &Path, encoded: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp_name = format!(
        "{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("runtime"),
        new_uuid()
    );
    let tmp = path.with_file_name(tmp_name);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> Result<(), String> {
        let mut file = opts.open(&tmp).map_err(|e| e.to_string())?;
        file.write_all(encoded).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRuntimeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub unset_env: BTreeSet<String>,
}

impl ProviderRuntimeConfig {
    pub fn is_empty(&self) -> bool {
        self.command.as_deref().is_none_or(|s| s.trim().is_empty())
            && self
                .config_dir
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self.args.is_empty()
            && self.env.is_empty()
            && self.unset_env.is_empty()
    }

    pub fn normalized(&self) -> Self {
        let command = self
            .command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let config_dir = self
            .config_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let args = self
            .args
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .map(ToString::to_string)
            .collect();
        let env: BTreeMap<String, String> = self
            .env
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), v.clone()))
            .collect();
        let unset_env: BTreeSet<String> = self
            .unset_env
            .iter()
            .map(|k| k.trim())
            .filter(|k| !k.is_empty() && !env.contains_key(*k))
            .map(ToString::to_string)
            .collect();
        Self {
            command,
            config_dir,
            args,
            env,
            unset_env,
        }
    }

    pub fn merge_over(&self, base: &Self) -> Self {
        let mut env = base.env.clone();
        for key in &self.unset_env {
            env.remove(key);
        }
        for (k, v) in &self.env {
            env.insert(k.clone(), v.clone());
        }
        Self {
            command: self.command.clone().or_else(|| base.command.clone()),
            config_dir: self.config_dir.clone().or_else(|| base.config_dir.clone()),
            args: if self.args.is_empty() {
                base.args.clone()
            } else {
                self.args.clone()
            },
            env,
            unset_env: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSettingsFile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub global: BTreeMap<String, ProviderRuntimeConfig>,
    #[serde(default)]
    pub projects: BTreeMap<String, BTreeMap<String, ProviderRuntimeConfig>>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRuntimeCapabilities {
    pub command_supported: bool,
    pub config_dir_supported: bool,
    pub profile_dir_supported: bool,
    pub profile_dir_env: Option<String>,
    pub exact_profile_dir_required: bool,
    pub args_supported: bool,
    pub env_vars_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeValidationIssue {
    pub field: String,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicting_account_id: Option<String>,
}

impl RuntimeValidationIssue {
    fn new(field: impl Into<String>, code: &str, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            code: code.to_string(),
            message: message.into(),
            key: None,
            account_id: None,
            conflicting_account_id: None,
        }
    }

    fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    fn with_accounts(
        mut self,
        account_id: impl Into<String>,
        conflicting_account_id: Option<impl Into<String>>,
    ) -> Self {
        self.account_id = Some(account_id.into());
        self.conflicting_account_id = conflicting_account_id.map(Into::into);
        self
    }
}

#[derive(Debug, Clone)]
pub struct AccountDirSnapshot {
    pub id: String,
    pub provider_kind: String,
    pub display_name: String,
    pub profile_isolation: String,
    pub profile_dir: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RuntimeValidationContext<'a> {
    pub provider: SupportedProvider,
    pub data_dir: &'a Path,
    pub home_dir: &'a Path,
    pub host_kind: &'a str,
    pub inherited_config_dir: Option<&'a str>,
    pub all_config_dirs: &'a [(String, String)],
    pub accounts: &'a [AccountDirSnapshot],
    pub account_dir_overrides: &'a BTreeMap<String, String>,
    pub other_provider_config_dirs: &'a BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRuntimeLaunch {
    pub command: Option<String>,
    pub config_dir: Option<PathBuf>,
    pub profile_dir_env: &'static str,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub args_supported: bool,
    pub config_dir_supported: bool,
}

pub fn runtime_settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join(RUNTIME_SETTINGS_FILE_NAME)
}

pub fn account_belongs_to_provider(acc: &AccountDirSnapshot, provider: SupportedProvider) -> bool {
    SupportedProvider::from_id(&acc.provider_kind).ok() == Some(provider)
}

pub fn capabilities_for_provider(provider: SupportedProvider) -> ProviderRuntimeCapabilities {
    let desc = provider.descriptor();
    let profile_env = desc.account_env.profile_dir.env_var_name();
    let multi = provider.account_capabilities();
    ProviderRuntimeCapabilities {
        command_supported: true,
        config_dir_supported: desc.capabilities.config_dir_override,
        profile_dir_supported: !profile_env.is_empty() && multi.isolated_multi_profile,
        profile_dir_env: (!profile_env.is_empty()).then(|| profile_env.to_string()),
        exact_profile_dir_required: provider.requires_exact_profile_dir(),
        args_supported: !allowed_arg_rules(provider).is_empty(),
        env_vars_supported: true,
    }
}

pub fn config_dir_note_for_provider(provider: SupportedProvider) -> Option<String> {
    if provider.descriptor().capabilities.config_dir_override {
        return None;
    }
    Some("이 프로바이더는 별도 설정 폴더 지정을 지원하지 않습니다.".to_string())
}

pub fn args_note_for_provider(provider: SupportedProvider) -> Option<String> {
    if capabilities_for_provider(provider).args_supported {
        return None;
    }
    Some("이 프로바이더는 추가 실행 인수를 지원하지 않습니다.".to_string())
}

pub fn default_config_dir_display(desc: &ProviderDescriptor) -> Option<String> {
    desc.capabilities
        .config_dir_override
        .then_some(desc.config_root)
        .flatten()
        .map(|spec| format!("~/{}", spec.dir))
}

pub fn reserved_env_vars_for_provider(provider: SupportedProvider) -> Vec<String> {
    let mut set = BTreeSet::new();
    for key in SYSTEM_RESERVED_ENV_VARS {
        set.insert((*key).to_string());
    }
    for desc in registered_descriptors() {
        let profile_env = desc.account_env.profile_dir.env_var_name();
        if !profile_env.is_empty() {
            set.insert(profile_env.to_ascii_uppercase());
        }
        for key in desc.credential_env_vars() {
            set.insert(key.to_ascii_uppercase());
        }
        for &(key, _) in desc.account_env.isolated_extra_env {
            if !key.is_empty() {
                set.insert(key.to_ascii_uppercase());
            }
        }
    }
    if let Some((key, _)) = provider.descriptor().cli_update.disable_auto_update_env
        && !key.is_empty()
    {
        set.insert(key.to_ascii_uppercase());
    }
    set.into_iter().collect()
}

pub fn is_reserved_env_var(key: &str, reserved: &[String]) -> bool {
    let upper = key.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    if RESERVED_ENV_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return true;
    }
    reserved.iter().any(|item| item == &upper)
}

pub fn is_secret_env_key(key: &str) -> bool {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = trimmed.replace('-', "_");
    if af_redact::spans::is_sensitive_key(&normalized)
        || af_redact::is_sensitive_header_name(trimmed)
    {
        return true;
    }
    let upper = normalized.to_ascii_uppercase();
    SECRET_ENV_SUBSTRINGS.iter().any(|sub| upper.contains(sub))
}

pub fn is_secret_env_value(key: &str, value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    if af_redact::spans::is_sensitive_key_value(key, trimmed) {
        return true;
    }
    af_redact::has_runtime_secret_value_prefix(trimmed)
        || af_redact::redact_sensitive_text(trimmed) != trimmed
}

fn is_valid_env_key_syntax(key: &str) -> bool {
    if key.is_empty() || key.len() > MAX_ENV_KEY_LEN {
        return false;
    }
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn normalize_comparable_dir(
    raw: &str,
    data_dir: &Path,
    home_dir: &Path,
    is_profile: bool,
) -> PathBuf {
    let trimmed = raw.trim();
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        home_dir.join(rest)
    } else if Path::new(trimmed).is_absolute() {
        PathBuf::from(trimmed)
    } else if is_profile {
        data_dir.join(trimmed)
    } else {
        PathBuf::from(trimmed)
    };
    PathBuf::from(normalize_lexical_path(&expanded))
}

fn comparable_dir_key(path: &Path) -> String {
    let key = login_name_key(path);
    let trimmed = key.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        fold_path_case(trimmed)
    }
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    let a = comparable_dir_key(left);
    let b = comparable_dir_key(right);
    path_equals_or_under_folded(&a, &b) || path_equals_or_under_folded(&b, &a)
}

pub fn expand_user_path(raw: &str, home_dir: &Path) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        home_dir.join(rest)
    } else {
        PathBuf::from(trimmed)
    }
}

fn has_disallowed_path_components(raw: &str) -> bool {
    Path::new(raw).components().any(|comp| {
        matches!(
            comp,
            Component::ParentDir | Component::CurDir | Component::Prefix(_)
        )
    })
}

fn has_symlink_under(base: &Path, path: &Path) -> bool {
    if let Ok(rel) = path.strip_prefix(base) {
        let mut cursor = base.to_path_buf();
        for comp in rel.components() {
            cursor.push(comp);
            if let Ok(meta) = fs::symlink_metadata(&cursor)
                && meta.file_type().is_symlink()
            {
                return true;
            }
        }
        return false;
    }
    let mut cursor = PathBuf::new();
    for comp in path.components() {
        cursor.push(comp);
        let macos_sys_link =
            cfg!(target_os = "macos") && matches!(cursor.to_str(), Some("/var" | "/tmp" | "/etc"));
        if macos_sys_link {
            continue;
        }
        if let Ok(meta) = fs::symlink_metadata(&cursor)
            && meta.file_type().is_symlink()
        {
            return true;
        }
    }
    false
}

fn validate_command(
    command: &str,
    provider: SupportedProvider,
    host_kind: &str,
    data_dir: &Path,
) -> Result<(), Box<RuntimeValidationIssue>> {
    if command != command.trim()
        || command.contains('\0')
        || command.chars().any(char::is_control)
        || command
            .chars()
            .any(|c| FORBIDDEN_COMMAND_CHARS.contains(&c))
    {
        return Err(Box::new(RuntimeValidationIssue::new(
            "command",
            "invalid_command",
            "실행 명령에 사용할 수 없는 문자가 포함되어 있습니다.",
        )));
    }
    if command.contains('\\') || command.chars().any(char::is_whitespace) {
        return Err(Box::new(RuntimeValidationIssue::new(
            "command",
            "invalid_command",
            "실행 명령은 공백 없는 파일 이름 또는 절대 경로여야 합니다.",
        )));
    }
    let allowed_binary = provider.descriptor().binary_name;
    if command.contains('/') {
        let path = Path::new(command);
        if !path.is_absolute() || has_disallowed_path_components(command) || command == "/" {
            return Err(Box::new(RuntimeValidationIssue::new(
                "command",
                "invalid_command",
                "실행 명령 경로는 '..', '.' 없는 절대 경로여야 합니다.",
            )));
        }
        if host_kind == "cloud_vm" {
            let data_key = comparable_dir_key(data_dir);
            let cmd_key = comparable_dir_key(path);
            if cmd_key == data_key || !path_equals_or_under_folded(&cmd_key, &data_key) {
                return Err(Box::new(RuntimeValidationIssue::new(
                    "command",
                    "command_outside_data_dir",
                    "클라우드 실행 환경의 실행 명령 절대 경로는 서버 데이터 폴더 아래여야 합니다.",
                )));
            }
            if has_symlink_under(data_dir, path) {
                return Err(Box::new(RuntimeValidationIssue::new(
                    "command",
                    "command_symlink",
                    "클라우드 실행 환경의 실행 명령 경로에 심볼릭 링크를 사용할 수 없습니다.",
                )));
            }
            if path.exists() {
                let Ok(canon_data) = fs::canonicalize(data_dir) else {
                    return Err(Box::new(RuntimeValidationIssue::new(
                        "command",
                        "command_outside_data_dir",
                        "클라우드 실행 환경의 데이터 폴더 실제 위치를 확인할 수 없습니다.",
                    )));
                };
                let Ok(canon_cmd) = fs::canonicalize(path) else {
                    return Err(Box::new(RuntimeValidationIssue::new(
                        "command",
                        "command_outside_data_dir",
                        "클라우드 실행 환경의 실행 명령 실제 위치를 확인할 수 없습니다.",
                    )));
                };
                if canon_cmd == canon_data || !canon_cmd.starts_with(&canon_data) {
                    return Err(Box::new(RuntimeValidationIssue::new(
                        "command",
                        "command_outside_data_dir",
                        "클라우드 실행 환경의 실행 명령이 서버 데이터 폴더 밖을 가리킵니다.",
                    )));
                }
            }
            let base_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if base_name != allowed_binary {
                return Err(Box::new(RuntimeValidationIssue::new(
                    "command",
                    "invalid_command",
                    format!(
                        "클라우드 실행 환경에서는 기본 실행 파일 이름({allowed_binary})만 지정할 수 있습니다."
                    ),
                )));
            }
        }
    } else {
        if matches!(command, "." | "..") {
            return Err(Box::new(RuntimeValidationIssue::new(
                "command",
                "invalid_command",
                "올바른 실행 파일 이름을 입력하세요.",
            )));
        }
        if host_kind == "cloud_vm" && command != allowed_binary {
            return Err(Box::new(RuntimeValidationIssue::new(
                "command",
                "invalid_command",
                format!(
                    "클라우드 실행 환경에서는 기본 실행 파일 이름({allowed_binary})만 지정할 수 있습니다."
                ),
            )));
        }
    }
    Ok(())
}

fn validate_config_dir(
    raw: &str,
    ctx: &RuntimeValidationContext<'_>,
    caps: &ProviderRuntimeCapabilities,
) -> Result<PathBuf, Box<RuntimeValidationIssue>> {
    if !caps.config_dir_supported {
        return Err(Box::new(RuntimeValidationIssue::new(
            "configDir",
            "config_dir_unsupported",
            "이 프로바이더는 별도 설정 폴더 지정을 지원하지 않습니다.",
        )));
    }
    if raw.is_empty() || raw != raw.trim() || raw.contains('\0') || raw.contains('\\') {
        return Err(Box::new(RuntimeValidationIssue::new(
            "configDir",
            "invalid_config_dir",
            "설정 폴더는 공백 패딩·백슬래시·NUL 없는 경로여야 합니다.",
        )));
    }
    if !raw.starts_with('/') && !raw.starts_with("~/") {
        return Err(Box::new(RuntimeValidationIssue::new(
            "configDir",
            "invalid_config_dir",
            "설정 폴더는 절대 경로(/) 또는 홈 경로(~/)로 시작해야 합니다.",
        )));
    }
    if raw == "/" || raw == "~/" || has_disallowed_path_components(raw) {
        return Err(Box::new(RuntimeValidationIssue::new(
            "configDir",
            "invalid_config_dir",
            "설정 폴더에 '.', '..' 또는 루트 경로는 사용할 수 없습니다.",
        )));
    }
    let resolved = expand_user_path(raw, ctx.home_dir);
    if ctx.host_kind == "cloud_vm" {
        let data_key = comparable_dir_key(ctx.data_dir);
        let cfg_key = comparable_dir_key(&resolved);
        if cfg_key == data_key || !path_equals_or_under_folded(&cfg_key, &data_key) {
            return Err(Box::new(RuntimeValidationIssue::new(
                "configDir",
                "config_dir_outside_data_dir",
                "클라우드 실행 환경의 설정 폴더는 서버 데이터 폴더 아래여야 합니다.",
            )));
        }
    }
    if has_symlink_under(ctx.home_dir, &resolved) {
        return Err(Box::new(RuntimeValidationIssue::new(
            "configDir",
            "config_dir_symlink",
            "설정 폴더 경로에 심볼릭 링크를 사용할 수 없습니다.",
        )));
    }
    Ok(resolved)
}

fn validate_args(args: &[String], provider: SupportedProvider) -> Vec<RuntimeValidationIssue> {
    let mut issues = Vec::new();
    if args.is_empty() {
        return issues;
    }
    let rules = allowed_arg_rules(provider);
    if rules.is_empty() {
        issues.push(RuntimeValidationIssue::new(
            "args",
            "extra_args_unsupported",
            "이 프로바이더는 추가 실행 인수를 지원하지 않습니다.",
        ));
        return issues;
    }
    if args.len() > MAX_EXTRA_ARGS {
        issues.push(RuntimeValidationIssue::new(
            "args",
            "too_many_args",
            format!("실행 인수는 최대 {MAX_EXTRA_ARGS}개까지 입력할 수 있습니다."),
        ));
        return issues;
    }
    let mut idx = 0usize;
    while idx < args.len() {
        let arg = &args[idx];
        if arg.is_empty()
            || arg.len() > MAX_EXTRA_ARG_LEN
            || arg.contains('\0')
            || arg.contains('\n')
            || arg.contains('\r')
        {
            issues.push(RuntimeValidationIssue::new(
                "args",
                "invalid_arg",
                format!(
                    "실행 인수 #{idx_1} 형식이 올바르지 않습니다.",
                    idx_1 = idx + 1
                ),
            ));
            idx += 1;
            continue;
        }
        if arg == "--" {
            issues.push(
                RuntimeValidationIssue::new(
                    "args",
                    "arg_not_allowed",
                    "인수 구분자(--)는 추가할 수 없습니다.",
                )
                .with_key("--"),
            );
            idx += 1;
            continue;
        }
        if is_secret_env_value("", arg) {
            issues.push(RuntimeValidationIssue::new(
                "args",
                "secret_arg_forbidden",
                "비밀 값이나 인증 토큰은 실행 인수에 넣을 수 없습니다. 시크릿 보관함(Vault)을 사용하세요.",
            ));
            idx += 1;
            continue;
        }
        let (flag, inline_value) = match arg.split_once('=') {
            Some((left, right)) => (left, Some(right)),
            None => (arg.as_str(), None),
        };
        let Some(rule) = rules.iter().find(|rule| match rule {
            AllowedArgRule::Bool(name) | AllowedArgRule::Enum(name, _) => *name == flag,
        }) else {
            issues.push(
                RuntimeValidationIssue::new(
                    "args",
                    "arg_not_allowed",
                    "허용되지 않은 실행 인수입니다. 권한·경로·설정 플래그는 추가할 수 없습니다.",
                )
                .with_key(flag),
            );
            idx += 1;
            continue;
        };
        match rule {
            AllowedArgRule::Bool(_) => {
                if inline_value.is_some() {
                    issues.push(
                        RuntimeValidationIssue::new(
                            "args",
                            "arg_not_allowed",
                            "값을 받지 않는 실행 인수입니다.",
                        )
                        .with_key(flag),
                    );
                }
                idx += 1;
            }
            AllowedArgRule::Enum(_, allowed) => {
                let val = if let Some(inline) = inline_value {
                    Some(inline)
                } else if idx + 1 < args.len() {
                    idx += 1;
                    Some(args[idx].as_str())
                } else {
                    None
                };
                match val {
                    Some(v) if allowed.contains(&v) => {}
                    _ => issues.push(
                        RuntimeValidationIssue::new(
                            "args",
                            "arg_not_allowed",
                            "허용되지 않은 실행 인수 값입니다.",
                        )
                        .with_key(flag),
                    ),
                }
                idx += 1;
            }
        }
    }
    issues
}

fn validate_env(
    env: &BTreeMap<String, String>,
    unset_env: &BTreeSet<String>,
    provider: SupportedProvider,
) -> Vec<RuntimeValidationIssue> {
    let mut issues = Vec::new();
    if env.len() + unset_env.len() > MAX_ENV_VARS {
        issues.push(RuntimeValidationIssue::new(
            "env",
            "too_many_env_vars",
            format!("환경 변수는 최대 {MAX_ENV_VARS}개까지 지정할 수 있습니다."),
        ));
        return issues;
    }
    let reserved = reserved_env_vars_for_provider(provider);
    for key in unset_env {
        if !is_valid_env_key_syntax(key) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "invalid_env_key",
                    "환경 변수 이름은 영문·밑줄로 시작하고 영문·숫자·밑줄만 사용할 수 있습니다.",
                )
                .with_key(key),
            );
        } else if is_reserved_env_var(key, &reserved) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "reserved_env_var",
                    "시스템이나 서버가 관리하는 예약 환경 변수는 해제할 수 없습니다.",
                )
                .with_key(key),
            );
        } else if is_secret_env_key(key) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "secret_env_var_forbidden",
                    "비밀 값으로 보이는 환경 변수는 일반 실행 설정에서 다룰 수 없습니다.",
                )
                .with_key(key),
            );
        }
    }
    for (key, value) in env {
        if !is_valid_env_key_syntax(key) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "invalid_env_key",
                    "환경 변수 이름은 영문·밑줄로 시작하고 영문·숫자·밑줄만 사용할 수 있습니다.",
                )
                .with_key(key),
            );
            continue;
        }
        if is_reserved_env_var(key, &reserved) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "reserved_env_var",
                    "시스템이나 서버가 관리하는 예약 환경 변수는 덮어쓸 수 없습니다.",
                )
                .with_key(key),
            );
            continue;
        }
        if is_secret_env_key(key) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "secret_env_var_forbidden",
                    "비밀 값으로 보이는 환경 변수는 일반 실행 설정에 저장할 수 없습니다. 시크릿 보관함(Vault)을 사용하세요.",
                )
                .with_key(key),
            );
            continue;
        }
        if value.len() > MAX_ENV_VALUE_LEN
            || value.contains('\0')
            || value.contains('\n')
            || value.contains('\r')
        {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "invalid_env_value",
                    "환경 변수 값에 허용되지 않는 제어 문자가 있거나 길이 상한을 초과했습니다.",
                )
                .with_key(key),
            );
            continue;
        }
        if is_secret_env_value(key, value) {
            issues.push(
                RuntimeValidationIssue::new(
                    "env",
                    "secret_env_value_forbidden",
                    "비밀 토큰 형식으로 보이는 값은 일반 실행 설정에 저장할 수 없습니다. 시크릿 보관함(Vault)을 사용하세요.",
                )
                .with_key(key),
            );
        }
    }
    issues
}

pub fn default_profile_dir_for_account(account_id: &str) -> String {
    format!("profiles/{account_id}")
}

fn validate_single_profile_dir_syntax(
    raw: &str,
    account: &AccountDirSnapshot,
    ctx: &RuntimeValidationContext<'_>,
) -> Result<PathBuf, Box<RuntimeValidationIssue>> {
    if raw.is_empty() || raw != raw.trim() || raw.contains('\0') || raw.contains('\\') {
        return Err(Box::new(
            RuntimeValidationIssue::new(
                "accountDirs",
                "invalid_profile_dir",
                "계정 폴더는 공백 패딩·백슬래시·NUL 없는 경로여야 합니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None),
        ));
    }
    if has_disallowed_path_components(raw) {
        return Err(Box::new(
            RuntimeValidationIssue::new(
                "accountDirs",
                "invalid_profile_dir",
                "계정 폴더에 '.', '..' 경로 구성 요소를 사용할 수 없습니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None),
        ));
    }
    let path = Path::new(raw);
    let data_key = comparable_dir_key(ctx.data_dir);
    let resolved = if raw.starts_with("~/") {
        let expanded = expand_user_path(raw, ctx.home_dir);
        let key = comparable_dir_key(&expanded);
        if key == data_key || !path_equals_or_under_folded(&key, &data_key) {
            return Err(Box::new(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "profile_dir_outside_data_dir",
                    "계정 폴더는 서버 데이터 폴더 아래 경로여야 합니다.",
                )
                .with_accounts(&account.id, Option::<&str>::None),
            ));
        }
        expanded
    } else if path.is_absolute() {
        let key = comparable_dir_key(path);
        if key == data_key || !path_equals_or_under_folded(&key, &data_key) {
            return Err(Box::new(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "profile_dir_outside_data_dir",
                    "계정 폴더는 서버 데이터 폴더 아래 경로여야 합니다.",
                )
                .with_accounts(&account.id, Option::<&str>::None),
            ));
        }
        path.to_path_buf()
    } else {
        ctx.data_dir.join(path)
    };
    let rel = resolved.strip_prefix(ctx.data_dir).ok().or_else(|| {
        let canon = fs::canonicalize(ctx.data_dir).ok()?;
        resolved.strip_prefix(canon).ok()
    });
    if ctx.host_kind == "cloud_vm" {
        let Some(rel_path) = rel else {
            return Err(Box::new(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "profile_dir_outside_data_dir",
                    "클라우드 실행 환경의 계정 폴더는 data_dir/profiles/ 아래여야 합니다.",
                )
                .with_accounts(&account.id, Option::<&str>::None),
            ));
        };
        let parts: Vec<_> = rel_path.components().collect();
        if parts.len() < 2 || parts[0].as_os_str() != "profiles" {
            return Err(Box::new(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "profile_dir_outside_profiles",
                    "클라우드 실행 환경의 계정 폴더는 data_dir/profiles/ 아래여야 합니다.",
                )
                .with_accounts(&account.id, Option::<&str>::None),
            ));
        }
    }
    if let Ok(provider) = SupportedProvider::from_id(&account.provider_kind)
        && provider.requires_exact_profile_dir()
    {
        let expected_rel = PathBuf::from("profiles").join(&account.id);
        if rel != Some(expected_rel.as_path()) {
            return Err(Box::new(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "exact_profile_dir_required",
                    format!(
                        "이 프로바이더의 계정 폴더는 profiles/{} 경로로 고정됩니다.",
                        account.id
                    ),
                )
                .with_accounts(&account.id, Option::<&str>::None),
            ));
        }
    }
    if has_symlink_under(ctx.data_dir, &resolved) {
        return Err(Box::new(
            RuntimeValidationIssue::new(
                "accountDirs",
                "profile_dir_symlink",
                "계정 폴더 경로에 심볼릭 링크를 사용할 수 없습니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None),
        ));
    }
    Ok(resolved)
}

pub fn validate_profile_dir_conflicts(
    data_dir: &Path,
    home_dir: &Path,
    target_account_id: Option<&str>,
    _target_provider: &str,
    candidate_raw_dir: &str,
    existing_accounts: &[AccountDirSnapshot],
    extra_config_dirs: &BTreeMap<String, String>,
) -> Vec<RuntimeValidationIssue> {
    let mut issues = Vec::new();
    let candidate_path = normalize_comparable_dir(candidate_raw_dir, data_dir, home_dir, true);

    for existing in existing_accounts {
        if target_account_id.is_some_and(|id| id == existing.id) {
            continue;
        }
        if existing.profile_isolation != "isolated_dir" {
            continue;
        }
        let other_raw = existing
            .profile_dir
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| default_profile_dir_for_account(&existing.id));
        let other_path = normalize_comparable_dir(&other_raw, data_dir, home_dir, true);
        if paths_overlap(&candidate_path, &other_path) {
            let mut issue = RuntimeValidationIssue::new(
                "profileDir",
                "account_dir_conflict",
                format!(
                    "“{}” 계정과 폴더가 겹칩니다. 다른 경로를 지정하세요.",
                    existing.display_name
                ),
            );
            issue.conflicting_account_id = Some(existing.id.clone());
            if let Some(id) = target_account_id {
                issue.account_id = Some(id.to_string());
            }
            issues.push(issue);
            break;
        }
    }

    let mut config_roots: Vec<PathBuf> = Vec::new();
    for override_dir in extra_config_dirs.values() {
        config_roots.push(normalize_comparable_dir(
            override_dir,
            data_dir,
            home_dir,
            false,
        ));
    }
    for desc in registered_descriptors() {
        if let Some(spec) = desc.config_root
            && !extra_config_dirs.contains_key(desc.id)
        {
            config_roots.push(home_dir.join(spec.dir));
        }
        if let Some(store) = desc.login_store {
            for rel in store.home_dirs {
                config_roots.push(home_dir.join(rel));
            }
        }
    }
    for root in config_roots {
        if paths_overlap(&candidate_path, &root) {
            let mut issue = RuntimeValidationIssue::new(
                "profileDir",
                "config_account_dir_conflict",
                "설정 폴더와 계정 폴더를 분리하세요.",
            );
            if let Some(id) = target_account_id {
                issue.account_id = Some(id.to_string());
            }
            issues.push(issue);
            break;
        }
    }

    issues
}

pub fn validate_runtime_config(
    config: &ProviderRuntimeConfig,
    ctx: &RuntimeValidationContext<'_>,
) -> Vec<RuntimeValidationIssue> {
    let normalized = config.normalized();
    let caps = capabilities_for_provider(ctx.provider);
    let mut issues = Vec::new();

    if let Some(ref command) = normalized.command
        && let Err(issue) = validate_command(command, ctx.provider, ctx.host_kind, ctx.data_dir)
    {
        issues.push(*issue);
    }

    let effective_config_dir: Option<PathBuf> = match normalized.config_dir.as_deref() {
        Some(raw) => match validate_config_dir(raw, ctx, &caps) {
            Ok(path) => Some(path),
            Err(issue) => {
                issues.push(*issue);
                None
            }
        },
        None => ctx
            .inherited_config_dir
            .map(|raw| normalize_comparable_dir(raw, ctx.data_dir, ctx.home_dir, false))
            .or_else(|| {
                ctx.provider
                    .descriptor()
                    .config_root
                    .map(|spec| ctx.home_dir.join(spec.dir))
            }),
    };

    issues.extend(validate_args(&normalized.args, ctx.provider));
    issues.extend(validate_env(
        &normalized.env,
        &normalized.unset_env,
        ctx.provider,
    ));

    for account_id in ctx.account_dir_overrides.keys() {
        let Some(account) = ctx.accounts.iter().find(|acc| &acc.id == account_id) else {
            issues.push(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "unknown_account",
                    "존재하지 않는 계정의 폴더는 수정할 수 없습니다.",
                )
                .with_accounts(account_id, Option::<&str>::None),
            );
            continue;
        };
        if !account_belongs_to_provider(account, ctx.provider) {
            issues.push(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "account_provider_mismatch",
                    "다른 프로바이더에 속한 계정의 폴더는 이 설정에서 수정할 수 없습니다.",
                )
                .with_accounts(account_id, Option::<&str>::None),
            );
            continue;
        }
        if account.profile_isolation != "isolated_dir" {
            issues.push(
                RuntimeValidationIssue::new(
                    "accountDirs",
                    "profile_dir_not_isolated",
                    "격리 폴더 계정만 계정 폴더를 지정할 수 있습니다.",
                )
                .with_accounts(account_id, Option::<&str>::None),
            );
        }
    }

    let mut effective_account_dirs: Vec<(&AccountDirSnapshot, PathBuf)> = Vec::new();
    for account in ctx.accounts {
        let belongs = account_belongs_to_provider(account, ctx.provider);
        let override_raw = belongs
            .then(|| {
                ctx.account_dir_overrides
                    .get(&account.id)
                    .map(String::as_str)
            })
            .flatten();
        if let Some(raw) = override_raw {
            if account.profile_isolation != "isolated_dir" {
                continue;
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                let fallback = normalize_comparable_dir(
                    &default_profile_dir_for_account(&account.id),
                    ctx.data_dir,
                    ctx.home_dir,
                    true,
                );
                effective_account_dirs.push((account, fallback));
                continue;
            }
            match validate_single_profile_dir_syntax(trimmed, account, ctx) {
                Ok(path) => effective_account_dirs.push((account, path)),
                Err(issue) => issues.push(*issue),
            }
        } else if account.profile_isolation == "isolated_dir" {
            let raw = account
                .profile_dir
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| default_profile_dir_for_account(&account.id));
            effective_account_dirs.push((
                account,
                normalize_comparable_dir(&raw, ctx.data_dir, ctx.home_dir, true),
            ));
        }
    }

    for i in 0..effective_account_dirs.len() {
        for j in (i + 1)..effective_account_dirs.len() {
            let (left_acc, left_path) = &effective_account_dirs[i];
            let (right_acc, right_path) = &effective_account_dirs[j];
            let touches_provider = account_belongs_to_provider(left_acc, ctx.provider)
                || account_belongs_to_provider(right_acc, ctx.provider);
            if touches_provider && paths_overlap(left_path, right_path) {
                issues.push(
                    RuntimeValidationIssue::new(
                        "accountDirs",
                        "account_dir_conflict",
                        format!(
                            "“{}” 계정과 “{}” 계정의 폴더가 겹칩니다. 다른 경로를 지정하세요.",
                            left_acc.display_name, right_acc.display_name
                        ),
                    )
                    .with_accounts(&left_acc.id, Some(&right_acc.id)),
                );
            }
        }
    }

    let mut check_config_dirs: Vec<PathBuf> = Vec::new();
    let mut flagged_conflict_dirs: Vec<PathBuf> = Vec::new();
    if let Some(ref cfg_path) = effective_config_dir {
        check_config_dirs.push(cfg_path.clone());
    }
    for (other_pid, raw) in ctx.all_config_dirs {
        let dir = normalize_comparable_dir(raw, ctx.data_dir, ctx.home_dir, false);
        if !check_config_dirs.contains(&dir) {
            check_config_dirs.push(dir.clone());
        }
        if other_pid != ctx.provider.id()
            && normalized.config_dir.is_some()
            && let Some(ref cfg_path) = effective_config_dir
            && paths_overlap(cfg_path, &dir)
            && !flagged_conflict_dirs.contains(&dir)
        {
            let label = SupportedProvider::from_id(other_pid)
                .map(|p| p.descriptor().display_name)
                .unwrap_or(other_pid.as_str());
            flagged_conflict_dirs.push(dir);
            issues.push(RuntimeValidationIssue::new(
                "configDir",
                "config_dir_conflict",
                format!("{label} 설정 폴더와 겹칩니다. 다른 경로를 지정하세요."),
            ));
        }
    }
    for desc in registered_descriptors() {
        if desc.id == ctx.provider.id() {
            continue;
        }
        if let Some(other_raw) = ctx.other_provider_config_dirs.get(desc.id) {
            let other = normalize_comparable_dir(other_raw, ctx.data_dir, ctx.home_dir, false);
            if !check_config_dirs.contains(&other) {
                check_config_dirs.push(other.clone());
            }
            if normalized.config_dir.is_some()
                && let Some(ref cfg_path) = effective_config_dir
                && paths_overlap(cfg_path, &other)
                && !flagged_conflict_dirs.contains(&other)
            {
                flagged_conflict_dirs.push(other);
                issues.push(RuntimeValidationIssue::new(
                    "configDir",
                    "config_dir_conflict",
                    format!(
                        "{} 설정 폴더와 겹칩니다. 다른 경로를 지정하세요.",
                        desc.display_name
                    ),
                ));
            }
        } else if let Some(spec) = desc.config_root {
            let other = ctx.home_dir.join(spec.dir);
            check_config_dirs.push(other.clone());
            if normalized.config_dir.is_some()
                && let Some(ref cfg_path) = effective_config_dir
                && paths_overlap(cfg_path, &other)
            {
                issues.push(RuntimeValidationIssue::new(
                    "configDir",
                    "config_dir_conflict",
                    format!(
                        "{} 기본 설정 폴더와 겹칩니다. 다른 경로를 지정하세요.",
                        desc.display_name
                    ),
                ));
            }
        }
        if let Some(store) = desc.login_store {
            for rel in store.home_dirs {
                check_config_dirs.push(ctx.home_dir.join(rel));
            }
        }
    }
    if let Some(store) = ctx.provider.descriptor().login_store {
        for rel in store.home_dirs {
            check_config_dirs.push(ctx.home_dir.join(rel));
        }
    }

    for cfg_path in &check_config_dirs {
        for (acc, acc_path) in &effective_account_dirs {
            let touches =
                account_belongs_to_provider(acc, ctx.provider) || normalized.config_dir.is_some();
            if touches && paths_overlap(cfg_path, acc_path) {
                issues.push(
                    RuntimeValidationIssue::new(
                        if ctx.account_dir_overrides.contains_key(&acc.id) {
                            "accountDirs"
                        } else {
                            "configDir"
                        },
                        "config_account_dir_conflict",
                        "설정 폴더와 계정 폴더를 분리하세요.",
                    )
                    .with_accounts(&acc.id, Option::<&str>::None),
                );
            }
        }
    }

    issues
}

pub fn redact_config_for_api(
    config: &ProviderRuntimeConfig,
    provider: SupportedProvider,
) -> ProviderRuntimeConfig {
    let reserved = reserved_env_vars_for_provider(provider);
    let args = if validate_args(&config.args, provider).is_empty() {
        config.args.clone()
    } else {
        Vec::new()
    };
    let env: BTreeMap<String, String> = config
        .env
        .iter()
        .filter(|(k, v)| {
            is_valid_env_key_syntax(k)
                && !is_reserved_env_var(k, &reserved)
                && !is_secret_env_key(k)
                && !is_secret_env_value(k, v)
                && v.len() <= MAX_ENV_VALUE_LEN
                && !v.contains('\0')
                && !v.contains('\n')
                && !v.contains('\r')
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let unset_env: BTreeSet<String> = config
        .unset_env
        .iter()
        .filter(|k| {
            is_valid_env_key_syntax(k)
                && !is_reserved_env_var(k, &reserved)
                && !is_secret_env_key(k)
        })
        .cloned()
        .collect();
    ProviderRuntimeConfig {
        command: config.command.clone(),
        config_dir: config.config_dir.clone(),
        args,
        env,
        unset_env,
    }
}

pub fn load_runtime_settings_file_strict(data_dir: &Path) -> Result<RuntimeSettingsFile, String> {
    let path = runtime_settings_path(data_dir);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(RuntimeSettingsFile {
                schema_version: 1,
                ..RuntimeSettingsFile::default()
            });
        }
        Err(err) => return Err(format!("Failed to read runtime settings: {err}")),
    };
    serde_json::from_slice(&bytes)
        .map_err(|err| format!("Runtime settings file is corrupted: {err}"))
}

pub fn load_runtime_settings_file(data_dir: &Path) -> RuntimeSettingsFile {
    load_runtime_settings_file_strict(data_dir).unwrap_or_else(|_| RuntimeSettingsFile {
        schema_version: 1,
        ..RuntimeSettingsFile::default()
    })
}

pub fn restore_runtime_settings_bytes(
    data_dir: &Path,
    previous: Option<&[u8]>,
) -> Result<(), String> {
    let _guard = store_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = runtime_settings_path(data_dir);
    match previous {
        Some(bytes) => write_private_atomic(&path, bytes),
        None => match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.to_string()),
        },
    }
}

pub fn modify_runtime_settings_file_with_backup<R, F>(
    data_dir: &Path,
    host_kind: &str,
    host_id: &str,
    modify: F,
) -> Result<(Option<Vec<u8>>, R), String>
where
    F: FnOnce(&mut RuntimeSettingsFile) -> Result<(bool, R), String>,
{
    let _guard = store_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = runtime_settings_path(data_dir);
    let previous = match fs::read(&path) {
        Ok(b) => Some(b),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(format!("Failed to read runtime settings: {err}")),
    };
    let mut file = match previous.as_deref() {
        Some(bytes) => serde_json::from_slice(bytes)
            .map_err(|err| format!("Runtime settings file is corrupted: {err}"))?,
        None => RuntimeSettingsFile {
            schema_version: 1,
            ..RuntimeSettingsFile::default()
        },
    };
    let (dirty, output) = modify(&mut file)?;
    if dirty {
        file.schema_version = 1;
        file.host_kind = Some(host_kind.to_string());
        file.host_id = Some(host_id.to_string());
        file.updated_at = Some(now_iso());
        file.global.retain(|_, cfg| !cfg.is_empty());
        file.projects.retain(|_, map| {
            map.retain(|_, cfg| !cfg.is_empty());
            !map.is_empty()
        });
        let encoded = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        write_private_atomic(&path, &encoded)?;
    }
    Ok((previous, output))
}

pub fn modify_runtime_settings_file<R, F>(
    data_dir: &Path,
    host_kind: &str,
    host_id: &str,
    modify: F,
) -> Result<R, String>
where
    F: FnOnce(&mut RuntimeSettingsFile) -> Result<(bool, R), String>,
{
    let (_, output) =
        modify_runtime_settings_file_with_backup(data_dir, host_kind, host_id, modify)?;
    Ok(output)
}

pub fn save_runtime_settings_file(
    data_dir: &Path,
    file: &mut RuntimeSettingsFile,
    host_kind: &str,
) -> Result<(), String> {
    let host_id = current_host_id_in(data_dir)?;
    let snapshot = file.clone();
    modify_runtime_settings_file(data_dir, host_kind, &host_id, |target| {
        *target = snapshot;
        Ok((true, ()))
    })?;
    Ok(())
}

pub fn config_dirs_excluding_slot(
    file: &RuntimeSettingsFile,
    provider_id: &str,
    project_id: Option<&str>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (pid, cfg) in &file.global {
        if project_id.is_none() && pid == provider_id {
            continue;
        }
        if let Some(ref dir) = cfg.config_dir
            && !dir.trim().is_empty()
        {
            out.push((pid.clone(), dir.trim().to_string()));
        }
    }
    for (proj_id, proj_map) in &file.projects {
        for (pid, cfg) in proj_map {
            if project_id == Some(proj_id.as_str()) && pid == provider_id {
                continue;
            }
            if let Some(ref dir) = cfg.config_dir
                && !dir.trim().is_empty()
            {
                out.push((pid.clone(), dir.trim().to_string()));
            }
        }
    }
    out
}

pub fn apply_config_dir_to_env(env: &mut BTreeMap<String, String>, rt: &ResolvedRuntimeLaunch) {
    if rt.config_dir_supported
        && !rt.profile_dir_env.is_empty()
        && !env.contains_key(rt.profile_dir_env)
        && let Some(ref config_dir) = rt.config_dir
    {
        env.insert(
            rt.profile_dir_env.to_string(),
            config_dir.display().to_string(),
        );
    }
}

pub fn effective_runtime_config_for(
    file: &RuntimeSettingsFile,
    provider_id: &str,
    project_id: Option<&str>,
) -> ProviderRuntimeConfig {
    let global = file
        .global
        .get(provider_id)
        .cloned()
        .unwrap_or_default()
        .normalized();
    let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return global;
    };
    let Some(project_cfg) = file.projects.get(pid).and_then(|map| map.get(provider_id)) else {
        return global;
    };
    project_cfg.normalized().merge_over(&global)
}

pub fn other_provider_config_dirs(
    file: &RuntimeSettingsFile,
    current_provider: SupportedProvider,
    project_id: Option<&str>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for provider in SupportedProvider::ALL {
        if provider == current_provider {
            continue;
        }
        let cfg = effective_runtime_config_for(file, provider.id(), project_id);
        if let Some(dir) = cfg.config_dir {
            out.insert(provider.id().to_string(), dir);
        }
    }
    out
}

pub fn configured_config_dirs(data_dir: &Path, home_dir: &Path) -> Result<Vec<PathBuf>, String> {
    if !runtime_settings_path(data_dir).is_file() {
        return Ok(Vec::new());
    }
    let file = load_runtime_settings_file_strict(data_dir)?;
    let mut out = Vec::new();
    let mut push_cfg = |cfg: &ProviderRuntimeConfig| {
        if let Some(ref raw) = cfg.config_dir {
            let trimmed = raw.trim();
            if !trimmed.is_empty()
                && !has_disallowed_path_components(trimmed)
                && (trimmed.starts_with('/') || trimmed.starts_with("~/"))
                && trimmed != "/"
                && trimmed != "~/"
            {
                let expanded = expand_user_path(trimmed, home_dir);
                if !out.contains(&expanded) {
                    out.push(expanded);
                }
            }
        }
    };
    for cfg in file.global.values() {
        push_cfg(cfg);
    }
    for proj_map in file.projects.values() {
        for cfg in proj_map.values() {
            push_cfg(cfg);
        }
    }
    Ok(out)
}

pub fn resolve_runtime_launch(
    data_dir: &Path,
    home_dir: &Path,
    provider: SupportedProvider,
    project_id: Option<&str>,
) -> Result<Option<ResolvedRuntimeLaunch>, String> {
    let path = runtime_settings_path(data_dir);
    if !path.is_file() {
        return Ok(None);
    }
    let file = load_runtime_settings_file_strict(data_dir)?;
    let host_kind = current_runtime_host_kind();
    let host_id = current_host_id_in(data_dir)?;
    if file
        .host_kind
        .as_deref()
        .is_some_and(|saved| saved != host_kind)
    {
        return Err("Runtime settings hostKind does not match this server.".to_string());
    }
    if file
        .host_id
        .as_deref()
        .is_some_and(|saved| saved != host_id)
    {
        return Err("Runtime settings hostId does not match this server.".to_string());
    }
    let cfg = effective_runtime_config_for(&file, provider.id(), project_id);
    if cfg.is_empty() {
        return Ok(None);
    }
    let caps = capabilities_for_provider(provider);
    let reserved = reserved_env_vars_for_provider(provider);
    let command = match cfg.command {
        Some(cmd) => {
            if !caps.command_supported {
                return Err(
                    "Runtime command override is not supported for this provider.".to_string(),
                );
            }
            if let Err(issue) = validate_command(&cmd, provider, host_kind, data_dir) {
                return Err(format!("{}: {}", issue.code, issue.message));
            }
            Some(cmd)
        }
        None => None,
    };
    let config_dir = match cfg.config_dir {
        Some(raw) => {
            if !caps.config_dir_supported
                || has_disallowed_path_components(&raw)
                || (!raw.starts_with('/') && !raw.starts_with("~/"))
                || raw == "/"
                || raw == "~/"
            {
                return Err("Saved runtime configDir is invalid.".to_string());
            }
            let expanded = expand_user_path(&raw, home_dir);
            if host_kind == "cloud_vm" {
                let data_key = comparable_dir_key(data_dir);
                let cfg_key = comparable_dir_key(&expanded);
                if cfg_key == data_key || !path_equals_or_under_folded(&cfg_key, &data_key) {
                    return Err("Saved runtime configDir escapes cloud_vm data_dir.".to_string());
                }
            }
            if has_symlink_under(home_dir, &expanded) {
                return Err("Saved runtime configDir contains a symlink.".to_string());
            }
            Some(expanded)
        }
        None => None,
    };
    if !cfg.args.is_empty()
        && (!caps.args_supported || !validate_args(&cfg.args, provider).is_empty())
    {
        return Err("Saved runtime args violate provider allowlist.".to_string());
    }
    let env: BTreeMap<String, String> = cfg
        .env
        .into_iter()
        .filter(|(k, v)| {
            is_valid_env_key_syntax(k)
                && !is_reserved_env_var(k, &reserved)
                && !is_secret_env_key(k)
                && !is_secret_env_value(k, v)
                && v.len() <= MAX_ENV_VALUE_LEN
                && !v.contains('\0')
                && !v.contains('\n')
                && !v.contains('\r')
        })
        .collect();
    if command.is_none() && config_dir.is_none() && cfg.args.is_empty() && env.is_empty() {
        return Ok(None);
    }
    Ok(Some(ResolvedRuntimeLaunch {
        command,
        config_dir,
        profile_dir_env: provider.descriptor().account_env.profile_dir.env_var_name(),
        args: cfg.args,
        env,
        args_supported: caps.args_supported,
        config_dir_supported: caps.config_dir_supported,
    }))
}

pub fn insert_runtime_args(args: &mut Vec<String>, extra: &[String]) {
    if extra.is_empty() {
        return;
    }
    let insert_at = if let Some(double_dash) = args.iter().position(|a| a == "--") {
        double_dash
    } else if let Some(prompt_flag) = args.iter().position(|a| a == "-p" || a == "--print") {
        prompt_flag
    } else {
        args.len()
    };
    args.splice(insert_at..insert_at, extra.iter().cloned());
}

pub fn snapshot_accounts_from_values(accounts: &[Value]) -> Vec<AccountDirSnapshot> {
    accounts
        .iter()
        .filter_map(|acc| {
            let id = acc.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let provider_kind = acc
                .get("providerKind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let display_name = acc
                .get("label")
                .or_else(|| acc.get("displayName"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&id)
                .to_string();
            let profile_isolation = acc
                .get("profileIsolation")
                .and_then(Value::as_str)
                .unwrap_or("host_default")
                .trim()
                .to_string();
            let profile_dir = acc
                .get("profileDir")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            Some(AccountDirSnapshot {
                id,
                provider_kind,
                display_name,
                profile_isolation,
                profile_dir,
            })
        })
        .collect()
}

pub fn normalize_host_kind(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "local_mac" => Some("local_mac"),
        "local_other" => Some("local_other"),
        "cloud_vm" => Some("cloud_vm"),
        _ => None,
    }
}

pub fn current_runtime_host_kind() -> &'static str {
    if let Ok(raw) = std::env::var("AFDESK_HOST_KIND")
        && let Some(norm) = normalize_host_kind(&raw)
    {
        return norm;
    }
    if cfg!(target_os = "macos") {
        "local_mac"
    } else {
        "local_other"
    }
}

pub fn current_host_id_in(data_dir: &Path) -> Result<String, String> {
    if let Ok(raw) = std::env::var("AFDESK_HOST_ID") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let _guard = host_id_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = data_dir.join(RUNTIME_HOST_ID_FILE_NAME);
    match fs::read_to_string(&path) {
        Ok(existing) => {
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(format!("Failed to read runtime host id: {err}")),
    }
    let generated = format!("host-{}", new_uuid());
    write_private_atomic(&path, generated.as_bytes())
        .map_err(|err| format!("Failed to persist runtime host id: {err}"))?;
    Ok(generated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_account(
        id: &str,
        provider: &str,
        label: &str,
        profile_dir: Option<&str>,
    ) -> AccountDirSnapshot {
        AccountDirSnapshot {
            id: id.to_string(),
            provider_kind: provider.to_string(),
            display_name: label.to_string(),
            profile_isolation: "isolated_dir".to_string(),
            profile_dir: profile_dir.map(ToString::to_string),
        }
    }

    #[test]
    fn rejects_reserved_and_secret_env_vars_without_echoing_values() {
        let tmp = std::env::temp_dir().join(format!("af-rt-env-{}", uuid::Uuid::new_v4()));
        let home = tmp.join("home");
        fs::create_dir_all(&home).unwrap();
        let mut env = BTreeMap::new();
        env.insert("HOME".to_string(), "/tmp/evil".to_string());
        env.insert("CODEX_HOME".to_string(), "/tmp/evil".to_string());
        env.insert("AF_SECRET_MODE".to_string(), "1".to_string());
        env.insert(
            "CUSTOM_API_KEY".to_string(),
            "super-secret-value-123".to_string(),
        );
        env.insert(
            "MY_NOTE".to_string(),
            "authorization: bearer verysecret".to_string(),
        );
        env.insert("SAFE_FLAG".to_string(), "enabled".to_string());
        env.insert("SHORT_NOTE".to_string(), "note ghs_ab".to_string());
        let cfg = ProviderRuntimeConfig {
            env,
            ..ProviderRuntimeConfig::default()
        };
        let overrides = BTreeMap::new();
        let other_cfg = BTreeMap::new();
        let ctx = RuntimeValidationContext {
            provider: SupportedProvider::Codex,
            data_dir: &tmp,
            home_dir: &home,
            host_kind: "local_mac",
            inherited_config_dir: None,
            all_config_dirs: &[],
            accounts: &[],
            account_dir_overrides: &overrides,
            other_provider_config_dirs: &other_cfg,
        };
        let issues = validate_runtime_config(&cfg, &ctx);
        assert!(
            issues
                .iter()
                .any(|i| i.key.as_deref() == Some("HOME") && i.code == "reserved_env_var")
        );
        assert!(
            issues
                .iter()
                .any(|i| i.key.as_deref() == Some("CODEX_HOME") && i.code == "reserved_env_var")
        );
        assert!(
            issues
                .iter()
                .any(|i| i.key.as_deref() == Some("AF_SECRET_MODE") && i.code == "reserved_env_var")
        );
        assert!(issues.iter().any(|i| {
            i.key.as_deref() == Some("CUSTOM_API_KEY") && i.code == "secret_env_var_forbidden"
        }));
        assert!(issues.iter().any(|i| {
            i.key.as_deref() == Some("MY_NOTE") && i.code == "secret_env_value_forbidden"
        }));
        assert!(!issues.iter().any(|i| i.key.as_deref() == Some("SAFE_FLAG")));
        assert!(
            !issues
                .iter()
                .any(|i| i.key.as_deref() == Some("SHORT_NOTE"))
        );
        for rule in af_redact::KNOWN_PLAINTEXT_SECRET_PREFIX_RULES {
            if rule.runtime_value {
                assert!(is_secret_env_value("", &format!("{}abc123", rule.prefix)));
                assert!(is_secret_env_value(
                    "",
                    &format!("note {}abc123", rule.prefix.to_ascii_lowercase())
                ));
                assert!(is_secret_env_value(
                    "",
                    &format!("note {}abc123", rule.prefix.to_ascii_uppercase())
                ));
            } else {
                let covered_by_runtime_prefix = af_redact::KNOWN_PLAINTEXT_SECRET_PREFIX_RULES
                    .iter()
                    .any(|other| other.runtime_value && rule.prefix.starts_with(other.prefix));
                assert_eq!(
                    is_secret_env_value("MY_NOTE", &format!("note {}ab", rule.prefix)),
                    covered_by_runtime_prefix,
                    "prefix={}",
                    rule.prefix
                );
                assert!(is_secret_env_value(
                    "MY_NOTE",
                    &format!("note {}{}", rule.prefix, "0123456789abcdef")
                ));
            }
        }
        for sample in ["-----BEGIN key", "bearer tok", "note xai-abc123"] {
            assert!(is_secret_env_value("", sample), "sample={sample:?}");
        }
        for benign in ["enabled", "never", "disk-cleanup", "note ghs_ab"] {
            assert!(!is_secret_env_value("SAFE_FLAG", benign));
        }
        let serialized = serde_json::to_string(&issues).unwrap();
        assert!(!serialized.contains("super-secret-value-123"));
        assert!(!serialized.contains("verysecret"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn enforces_cross_provider_alias_and_non_isolated_account_checks() {
        let tmp = std::env::temp_dir().join(format!("af-rt-cap-{}", uuid::Uuid::new_v4()));
        let home = tmp.join("home");
        fs::create_dir_all(&home).unwrap();
        let other_cfg = BTreeMap::new();

        let accounts = vec![
            mk_account("claude-1", "claude", "클로드", Some("profiles/claude-1")),
            mk_account(
                "agy-alias",
                "antigravity",
                "별칭",
                Some("profiles/agy-alias"),
            ),
            AccountDirSnapshot {
                id: "host-1".to_string(),
                provider_kind: "codex".to_string(),
                display_name: "기본".to_string(),
                profile_isolation: "host_default".to_string(),
                profile_dir: None,
            },
        ];
        let mut overrides = BTreeMap::new();
        overrides.insert("claude-1".to_string(), "x".to_string());
        overrides.insert("missing-acc".to_string(), "profiles/missing".to_string());
        overrides.insert("host-1".to_string(), "profiles/host-1".to_string());
        let ctx = RuntimeValidationContext {
            provider: SupportedProvider::Codex,
            data_dir: &tmp,
            home_dir: &home,
            host_kind: "local_mac",
            inherited_config_dir: None,
            all_config_dirs: &[],
            accounts: &accounts,
            account_dir_overrides: &overrides,
            other_provider_config_dirs: &other_cfg,
        };
        let issues = validate_runtime_config(
            &ProviderRuntimeConfig {
                config_dir: Some(format!("{}/profiles/claude-1", tmp.display())),
                ..ProviderRuntimeConfig::default()
            },
            &ctx,
        );
        assert!(issues.iter().any(|i| i.code == "account_provider_mismatch"));
        assert!(issues.iter().any(|i| i.code == "unknown_account"));
        assert!(issues.iter().any(|i| i.code == "profile_dir_not_isolated"));
        assert!(
            issues
                .iter()
                .any(|i| i.code == "config_account_dir_conflict")
        );

        assert!(account_belongs_to_provider(
            &accounts[1],
            SupportedProvider::Agy
        ));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn enforces_strict_arg_allowlist_and_cloud_vm_command_bounds() {
        for bad in [
            vec!["-c", "sandbox_mode=danger-full-access"],
            vec!["--allowedTools", "Bash"],
            vec!["--"],
            vec!["Authorization: Bearer tok"],
            vec!["bearer secret"],
        ] {
            let args: Vec<String> = bad.into_iter().map(ToString::to_string).collect();
            assert!(!validate_args(&args, SupportedProvider::Codex).is_empty());
        }
        assert!(
            validate_args(
                &["--color".to_string(), "never".to_string()],
                SupportedProvider::Codex
            )
            .is_empty()
        );
        assert!(validate_args(&["--color=auto".to_string()], SupportedProvider::Codex).is_empty());
        assert!(
            !validate_args(
                &["--color".to_string(), "invalid".to_string()],
                SupportedProvider::Codex
            )
            .is_empty()
        );
        assert!(
            !validate_args(
                &["--allowedTools".to_string(), "Bash".to_string()],
                SupportedProvider::Claude
            )
            .is_empty()
        );
        assert_eq!(
            validate_command(
                "/bin/sh",
                SupportedProvider::Codex,
                "cloud_vm",
                Path::new("/data")
            )
            .unwrap_err()
            .code,
            "command_outside_data_dir"
        );
        assert!(
            validate_command(
                "python3.12",
                SupportedProvider::Codex,
                "cloud_vm",
                Path::new("/data")
            )
            .is_err()
        );
        assert!(
            validate_command(
                "curl",
                SupportedProvider::Codex,
                "cloud_vm",
                Path::new("/data")
            )
            .is_err()
        );
        assert!(
            validate_command(
                "codex",
                SupportedProvider::Codex,
                "cloud_vm",
                Path::new("/data")
            )
            .is_ok()
        );
        assert!(
            validate_command(
                "/data/bin/codex",
                SupportedProvider::Codex,
                "cloud_vm",
                Path::new("/data")
            )
            .is_ok()
        );
        #[cfg(unix)]
        {
            let tmp = std::env::temp_dir().join(format!("af-rt-sym-{}", uuid::Uuid::new_v4()));
            let data = tmp.join("data");
            let bin_dir = data.join("bin");
            fs::create_dir_all(&bin_dir).unwrap();
            let outside = tmp.join("outside-bin");
            fs::write(&outside, b"#!/bin/sh\n").unwrap();
            let link = bin_dir.join("codex");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert_eq!(
                validate_command(
                    link.to_str().unwrap(),
                    SupportedProvider::Codex,
                    "cloud_vm",
                    &data
                )
                .unwrap_err()
                .code,
                "command_symlink"
            );
            let _ = fs::remove_dir_all(&tmp);
        }
    }

    #[test]
    fn merges_unset_env_redacts_secrets_and_rejects_corrupt_writes() {
        let tmp = std::env::temp_dir().join(format!("af-rt-store-{}", uuid::Uuid::new_v4()));
        let home = tmp.join("home");
        fs::create_dir_all(&home).unwrap();
        let mut file = RuntimeSettingsFile::default();
        file.global.insert(
            "codex".to_string(),
            ProviderRuntimeConfig {
                command: Some("/usr/local/bin/codex".to_string()),
                args: vec!["--color".to_string(), "never".to_string()],
                env: BTreeMap::from([
                    ("A".to_string(), "1".to_string()),
                    ("B".to_string(), "2".to_string()),
                    ("HOME".to_string(), "/bad".to_string()),
                    ("API_KEY".to_string(), "leak-me".to_string()),
                ]),
                config_dir: None,
                unset_env: BTreeSet::new(),
            },
        );
        let mut proj = BTreeMap::new();
        proj.insert(
            "codex".to_string(),
            ProviderRuntimeConfig {
                env: BTreeMap::from([("C".to_string(), "3".to_string())]),
                unset_env: BTreeSet::from(["A".to_string()]),
                ..ProviderRuntimeConfig::default()
            },
        );
        file.projects.insert("p-1".to_string(), proj);
        save_runtime_settings_file(&tmp, &mut file, current_runtime_host_kind()).unwrap();

        let resolved = resolve_runtime_launch(&tmp, &home, SupportedProvider::Codex, Some("p-1"))
            .unwrap()
            .expect("resolved runtime launch");
        assert_eq!(resolved.env.get("B").map(String::as_str), Some("2"));
        assert_eq!(resolved.env.get("C").map(String::as_str), Some("3"));
        assert!(!resolved.env.contains_key("A"));
        assert!(!resolved.env.contains_key("HOME"));
        assert!(!resolved.env.contains_key("API_KEY"));

        let redacted =
            redact_config_for_api(file.global.get("codex").unwrap(), SupportedProvider::Codex);
        assert!(!redacted.env.contains_key("API_KEY"));
        assert!(!redacted.env.contains_key("HOME"));

        let inherited = format!("{}/codex-global", tmp.display());
        let acc = vec![mk_account(
            "codex-a",
            "codex",
            "A",
            Some("profiles/codex-a"),
        )];
        let mut ov = BTreeMap::new();
        ov.insert("codex-a".to_string(), "codex-global".to_string());
        let all_dirs = vec![("codex".to_string(), inherited.clone())];
        let proj_issues = validate_runtime_config(
            &ProviderRuntimeConfig::default(),
            &RuntimeValidationContext {
                provider: SupportedProvider::Codex,
                data_dir: &tmp,
                home_dir: &home,
                host_kind: "local_mac",
                inherited_config_dir: Some(&inherited),
                all_config_dirs: &all_dirs,
                accounts: &acc,
                account_dir_overrides: &ov,
                other_provider_config_dirs: &BTreeMap::new(),
            },
        );
        assert!(
            proj_issues
                .iter()
                .any(|i| i.code == "config_account_dir_conflict")
        );

        let shared_dir = format!("{}/shared-provider-home", tmp.display());
        let cross_dirs = vec![("claude".to_string(), shared_dir.clone())];
        let cross_scope_issues = validate_runtime_config(
            &ProviderRuntimeConfig {
                config_dir: Some(shared_dir),
                ..ProviderRuntimeConfig::default()
            },
            &RuntimeValidationContext {
                provider: SupportedProvider::Codex,
                data_dir: &tmp,
                home_dir: &home,
                host_kind: "local_mac",
                inherited_config_dir: None,
                all_config_dirs: &cross_dirs,
                accounts: &[],
                account_dir_overrides: &BTreeMap::new(),
                other_provider_config_dirs: &BTreeMap::new(),
            },
        );
        assert!(
            cross_scope_issues
                .iter()
                .any(|i| i.code == "config_dir_conflict")
        );

        fs::write(runtime_settings_path(&tmp), b"{not valid json").unwrap();
        assert!(
            resolve_runtime_launch(&tmp, &home, SupportedProvider::Codex, Some("p-1")).is_err()
        );
        let host_id = current_host_id_in(&tmp).unwrap();
        let err = modify_runtime_settings_file(&tmp, current_runtime_host_kind(), &host_id, |_| {
            Ok((true, ()))
        });
        assert!(err.is_err());

        let _ = fs::remove_dir_all(&tmp);
    }
}
