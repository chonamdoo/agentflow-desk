use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use af_desk_db::write::now_iso;
use af_protocol::policy::{fold_path_case, normalize_lexical_path, path_equals_or_under_folded};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::login_dirs::login_name_key;
use super::{ProviderDescriptor, SupportedProvider, TurnOutput, registered_descriptors};

pub const RUNTIME_SETTINGS_FILE_NAME: &str = "provider-runtime-settings.json";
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

const SECRET_VALUE_PREFIXES: &[&str] = &[
    "-----BEGIN ",
    "AIza",
    "Bearer ",
    "gho_",
    "ghp_",
    "github_pat_",
    "sk-",
    "xai-",
    "xoxb-",
    "xoxp-",
];

const FORBIDDEN_ARG_FLAGS: &[&str] = &[
    "--add-dir",
    "--allow-dangerously-skip-permissions",
    "--approval-mode",
    "--ask-for-approval",
    "--bypass-approvals-and-sandbox",
    "--cwd",
    "--dangerously-bypass-approvals-and-sandbox",
    "--dangerously-skip-permissions",
    "--disable-sandbox",
    "--exec",
    "--mcp-config",
    "--no-sandbox",
    "--permission-mode",
    "--sandbox",
    "--setting-sources",
    "--settings",
    "--yolo",
];

const SECRET_ARG_FLAG_TOKENS: &[&str] = &[
    "access-token",
    "api-key",
    "apikey",
    "auth-token",
    "bearer",
    "client-secret",
    "credential",
    "passwd",
    "password",
    "private-key",
    "secret",
    "session-token",
    "token",
];

const FORBIDDEN_COMMAND_CHARS: &[char] = &[';', '|', '&', '`', '$', '<', '>'];

static STORE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn store_lock() -> &'static Mutex<()> {
    STORE_LOCK.get_or_init(|| Mutex::new(()))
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
        let env = self
            .env
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), v.clone()))
            .collect();
        Self {
            command,
            config_dir,
            args,
            env,
        }
    }

    pub fn merge_over(&self, base: &Self) -> Self {
        let mut env = base.env.clone();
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

pub fn capabilities_for_provider(provider: SupportedProvider) -> ProviderRuntimeCapabilities {
    let desc = provider.descriptor();
    let profile_env = desc.account_env.profile_dir.env_var_name();
    let multi = provider.account_capabilities();
    ProviderRuntimeCapabilities {
        command_supported: true,
        config_dir_supported: desc.config_root.is_some(),
        profile_dir_supported: !profile_env.is_empty() && multi.isolated_multi_profile,
        profile_dir_env: (!profile_env.is_empty()).then(|| profile_env.to_string()),
        exact_profile_dir_required: provider.requires_exact_profile_dir(),
        args_supported: matches!(desc.turn.output, TurnOutput::Stream(_)),
        env_vars_supported: true,
    }
}

pub fn config_dir_note_for_provider(provider: SupportedProvider) -> Option<String> {
    let desc = provider.descriptor();
    if desc.config_root.is_some() {
        return None;
    }
    Some("이 프로바이더는 별도 설정 폴더 지정을 지원하지 않습니다.".to_string())
}

pub fn args_note_for_provider(provider: SupportedProvider) -> Option<String> {
    if matches!(provider.descriptor().turn.output, TurnOutput::Stream(_)) {
        return None;
    }
    Some("이 프로바이더는 추가 실행 인수를 지원하지 않습니다.".to_string())
}

pub fn default_config_dir_display(desc: &ProviderDescriptor) -> Option<String> {
    desc.config_root.map(|spec| format!("~/{}", spec.dir))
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
    let desc = provider.descriptor();
    if let Some((key, _)) = desc.cli_update.disable_auto_update_env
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
    SECRET_VALUE_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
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
    let lexical = normalize_lexical_path(&expanded);
    PathBuf::from(lexical)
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
    let path = Path::new(raw);
    path.components().any(|comp| {
        matches!(
            comp,
            Component::ParentDir | Component::CurDir | Component::Prefix(_)
        )
    })
}

fn validate_command(command: &str) -> Result<(), RuntimeValidationIssue> {
    if command != command.trim()
        || command.contains('\0')
        || command.chars().any(char::is_control)
        || command
            .chars()
            .any(|c| FORBIDDEN_COMMAND_CHARS.contains(&c))
    {
        return Err(RuntimeValidationIssue::new(
            "command",
            "invalid_command",
            "실행 명령에 사용할 수 없는 문자가 포함되어 있습니다.",
        ));
    }
    if command.contains('\\') || command.chars().any(char::is_whitespace) {
        return Err(RuntimeValidationIssue::new(
            "command",
            "invalid_command",
            "실행 명령은 공백 없는 파일 이름 또는 절대 경로여야 합니다.",
        ));
    }
    if command.contains('/') {
        let path = Path::new(command);
        if !path.is_absolute() || has_disallowed_path_components(command) || command == "/" {
            return Err(RuntimeValidationIssue::new(
                "command",
                "invalid_command",
                "실행 명령 경로는 '..', '.' 없는 절대 경로여야 합니다.",
            ));
        }
    } else if matches!(command, "." | "..") {
        return Err(RuntimeValidationIssue::new(
            "command",
            "invalid_command",
            "올바른 실행 파일 이름을 입력하세요.",
        ));
    }
    Ok(())
}

fn validate_config_dir(
    raw: &str,
    ctx: &RuntimeValidationContext<'_>,
    caps: &ProviderRuntimeCapabilities,
) -> Result<PathBuf, RuntimeValidationIssue> {
    if !caps.config_dir_supported {
        return Err(RuntimeValidationIssue::new(
            "configDir",
            "config_dir_unsupported",
            "이 프로바이더는 별도 설정 폴더 지정을 지원하지 않습니다.",
        ));
    }
    if raw.is_empty() || raw != raw.trim() || raw.contains('\0') || raw.contains('\\') {
        return Err(RuntimeValidationIssue::new(
            "configDir",
            "invalid_config_dir",
            "설정 폴더는 공백 패딩·백슬래시·NUL 없는 경로여야 합니다.",
        ));
    }
    if !raw.starts_with('/') && !raw.starts_with("~/") {
        return Err(RuntimeValidationIssue::new(
            "configDir",
            "invalid_config_dir",
            "설정 폴더는 절대 경로(/) 또는 홈 경로(~/)로 시작해야 합니다.",
        ));
    }
    if raw == "/" || raw == "~/" || has_disallowed_path_components(raw) {
        return Err(RuntimeValidationIssue::new(
            "configDir",
            "invalid_config_dir",
            "설정 폴더에 '.', '..' 또는 루트 경로는 사용할 수 없습니다.",
        ));
    }
    let resolved = expand_user_path(raw, ctx.home_dir);
    if ctx.host_kind == "cloud_vm" {
        let data_key = comparable_dir_key(ctx.data_dir);
        let cfg_key = comparable_dir_key(&resolved);
        if cfg_key == data_key || !path_equals_or_under_folded(&cfg_key, &data_key) {
            return Err(RuntimeValidationIssue::new(
                "configDir",
                "config_dir_outside_data_dir",
                "클라우드 실행 환경의 설정 폴더는 서버 데이터 폴더 아래여야 합니다.",
            ));
        }
    }
    if has_symlink_under(ctx.home_dir, &resolved) {
        return Err(RuntimeValidationIssue::new(
            "configDir",
            "config_dir_symlink",
            "설정 폴더 경로에 심볼릭 링크를 사용할 수 없습니다.",
        ));
    }
    Ok(resolved)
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

fn arg_flag_name(arg: &str) -> Option<&str> {
    if !arg.starts_with('-') {
        return None;
    }
    Some(arg.split('=').next().unwrap_or(arg))
}

fn is_forbidden_arg_flag(arg: &str) -> bool {
    let Some(flag) = arg_flag_name(arg) else {
        return false;
    };
    let lower = flag.to_ascii_lowercase();
    let stripped = lower.strip_prefix("--").unwrap_or("");
    FORBIDDEN_ARG_FLAGS.contains(&lower.as_str()) || stripped == ["full", "auto"].join("-")
}

fn is_secret_arg_flag(arg: &str) -> bool {
    let Some(flag) = arg_flag_name(arg) else {
        return false;
    };
    let lower = flag.trim_start_matches('-').to_ascii_lowercase();
    SECRET_ARG_FLAG_TOKENS
        .iter()
        .any(|token| lower == *token || lower.ends_with(token))
}

fn arg_carries_secret_value(arg: &str) -> bool {
    if let Some((_, value)) = arg.split_once('=')
        && is_secret_env_value("", value)
    {
        return true;
    }
    SECRET_VALUE_PREFIXES
        .iter()
        .any(|prefix| arg.starts_with(prefix))
}

fn validate_args(
    args: &[String],
    caps: &ProviderRuntimeCapabilities,
) -> Vec<RuntimeValidationIssue> {
    let mut issues = Vec::new();
    if args.is_empty() {
        return issues;
    }
    if !caps.args_supported {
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
    for (idx, arg) in args.iter().enumerate() {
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
            continue;
        }
        if is_forbidden_arg_flag(arg) {
            issues.push(
                RuntimeValidationIssue::new(
                    "args",
                    "forbidden_arg_flag",
                    "권한·샌드박스·설정 경계를 바꾸는 인수는 추가할 수 없습니다.",
                )
                .with_key(arg_flag_name(arg).unwrap_or(arg)),
            );
            continue;
        }
        if is_secret_arg_flag(arg) || arg_carries_secret_value(arg) {
            issues.push(RuntimeValidationIssue::new(
                "args",
                "secret_arg_forbidden",
                "비밀 값이나 인증 토큰은 실행 인수에 넣을 수 없습니다. 시크릿 보관함(Vault)을 사용하세요.",
            ));
        }
    }
    issues
}

fn validate_env(
    env: &BTreeMap<String, String>,
    provider: SupportedProvider,
) -> Vec<RuntimeValidationIssue> {
    let mut issues = Vec::new();
    if env.len() > MAX_ENV_VARS {
        issues.push(RuntimeValidationIssue::new(
            "env",
            "too_many_env_vars",
            format!("환경 변수는 최대 {MAX_ENV_VARS}개까지 추가할 수 있습니다."),
        ));
        return issues;
    }
    let reserved = reserved_env_vars_for_provider(provider);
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
) -> Result<PathBuf, RuntimeValidationIssue> {
    if raw.is_empty() || raw != raw.trim() || raw.contains('\0') || raw.contains('\\') {
        return Err(RuntimeValidationIssue::new(
            "accountDirs",
            "invalid_profile_dir",
            "계정 폴더는 공백 패딩·백슬래시·NUL 없는 경로여야 합니다.",
        )
        .with_accounts(&account.id, Option::<&str>::None));
    }
    if has_disallowed_path_components(raw) {
        return Err(RuntimeValidationIssue::new(
            "accountDirs",
            "invalid_profile_dir",
            "계정 폴더에 '.', '..' 경로 구성 요소를 사용할 수 없습니다.",
        )
        .with_accounts(&account.id, Option::<&str>::None));
    }
    let path = Path::new(raw);
    let data_key = comparable_dir_key(ctx.data_dir);
    let resolved = if raw.starts_with("~/") {
        let expanded = expand_user_path(raw, ctx.home_dir);
        let key = comparable_dir_key(&expanded);
        if key == data_key || !path_equals_or_under_folded(&key, &data_key) {
            return Err(RuntimeValidationIssue::new(
                "accountDirs",
                "profile_dir_outside_data_dir",
                "계정 폴더는 서버 데이터 폴더 아래 경로여야 합니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None));
        }
        expanded
    } else if path.is_absolute() {
        let key = comparable_dir_key(path);
        if key == data_key || !path_equals_or_under_folded(&key, &data_key) {
            return Err(RuntimeValidationIssue::new(
                "accountDirs",
                "profile_dir_outside_data_dir",
                "계정 폴더는 서버 데이터 폴더 아래 경로여야 합니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None));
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
            return Err(RuntimeValidationIssue::new(
                "accountDirs",
                "profile_dir_outside_data_dir",
                "클라우드 실행 환경의 계정 폴더는 data_dir/profiles/ 아래여야 합니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None));
        };
        let parts: Vec<_> = rel_path.components().collect();
        if parts.len() < 2 || parts[0].as_os_str() != "profiles" {
            return Err(RuntimeValidationIssue::new(
                "accountDirs",
                "profile_dir_outside_profiles",
                "클라우드 실행 환경의 계정 폴더는 data_dir/profiles/ 아래여야 합니다.",
            )
            .with_accounts(&account.id, Option::<&str>::None));
        }
    }
    if let Ok(provider) = SupportedProvider::from_id(&account.provider_kind)
        && provider.requires_exact_profile_dir()
    {
        let expected_rel = PathBuf::from("profiles").join(&account.id);
        if rel != Some(expected_rel.as_path()) {
            return Err(RuntimeValidationIssue::new(
                "accountDirs",
                "exact_profile_dir_required",
                format!(
                    "이 프로바이더의 계정 폴더는 profiles/{} 경로로 고정됩니다.",
                    account.id
                ),
            )
            .with_accounts(&account.id, Option::<&str>::None));
        }
    }
    if has_symlink_under(ctx.data_dir, &resolved) {
        return Err(RuntimeValidationIssue::new(
            "accountDirs",
            "profile_dir_symlink",
            "계정 폴더 경로에 심볼릭 링크를 사용할 수 없습니다.",
        )
        .with_accounts(&account.id, Option::<&str>::None));
    }
    Ok(resolved)
}

pub fn validate_profile_dir_conflicts(
    data_dir: &Path,
    home_dir: &Path,
    target_account_id: Option<&str>,
    target_provider: &str,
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
    let _ = target_provider;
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
        && let Err(issue) = validate_command(command)
    {
        issues.push(issue);
    }

    let effective_config_dir: Option<PathBuf> = match normalized.config_dir.as_deref() {
        Some(raw) => match validate_config_dir(raw, ctx, &caps) {
            Ok(path) => Some(path),
            Err(issue) => {
                issues.push(issue);
                None
            }
        },
        None => ctx
            .provider
            .descriptor()
            .config_root
            .map(|spec| ctx.home_dir.join(spec.dir)),
    };

    issues.extend(validate_args(&normalized.args, &caps));
    issues.extend(validate_env(&normalized.env, ctx.provider));

    let mut effective_account_dirs: Vec<(&AccountDirSnapshot, PathBuf)> = Vec::new();
    for account in ctx.accounts {
        let override_raw = ctx
            .account_dir_overrides
            .get(&account.id)
            .map(String::as_str);
        if let Some(raw) = override_raw {
            if !account
                .provider_kind
                .eq_ignore_ascii_case(ctx.provider.id())
            {
                continue;
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                if account.profile_isolation == "isolated_dir" {
                    let fallback = normalize_comparable_dir(
                        &default_profile_dir_for_account(&account.id),
                        ctx.data_dir,
                        ctx.home_dir,
                        true,
                    );
                    effective_account_dirs.push((account, fallback));
                }
                continue;
            }
            match validate_single_profile_dir_syntax(trimmed, account, ctx) {
                Ok(path) => effective_account_dirs.push((account, path)),
                Err(issue) => issues.push(issue),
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
            let touches_provider = left_acc
                .provider_kind
                .eq_ignore_ascii_case(ctx.provider.id())
                || right_acc
                    .provider_kind
                    .eq_ignore_ascii_case(ctx.provider.id());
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
    if let Some(ref cfg_path) = effective_config_dir {
        check_config_dirs.push(cfg_path.clone());
    }
    for desc in registered_descriptors() {
        if desc.id == ctx.provider.id() {
            continue;
        }
        if let Some(other_raw) = ctx.other_provider_config_dirs.get(desc.id) {
            let other = normalize_comparable_dir(other_raw, ctx.data_dir, ctx.home_dir, false);
            check_config_dirs.push(other.clone());
            if normalized.config_dir.is_some()
                && let Some(ref cfg_path) = effective_config_dir
                && paths_overlap(cfg_path, &other)
            {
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
            let touches = acc.provider_kind.eq_ignore_ascii_case(ctx.provider.id())
                || normalized.config_dir.is_some();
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

pub fn load_runtime_settings_file(data_dir: &Path) -> RuntimeSettingsFile {
    let path = runtime_settings_path(data_dir);
    let Ok(bytes) = fs::read(&path) else {
        return RuntimeSettingsFile {
            schema_version: 1,
            ..RuntimeSettingsFile::default()
        };
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| RuntimeSettingsFile {
        schema_version: 1,
        ..RuntimeSettingsFile::default()
    })
}

pub fn save_runtime_settings_file(
    data_dir: &Path,
    file: &mut RuntimeSettingsFile,
    host_kind: &str,
) -> Result<(), String> {
    let _guard = store_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    file.schema_version = 1;
    file.host_kind = Some(host_kind.to_string());
    file.updated_at = Some(now_iso());
    file.global.retain(|_, cfg| !cfg.is_empty());
    file.projects.retain(|_, map| {
        map.retain(|_, cfg| !cfg.is_empty());
        !map.is_empty()
    });
    let path = runtime_settings_path(data_dir);
    let encoded = serde_json::to_vec_pretty(file).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&tmp, &encoded).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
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

pub fn resolve_runtime_launch(
    data_dir: &Path,
    home_dir: &Path,
    provider: SupportedProvider,
    project_id: Option<&str>,
) -> Option<ResolvedRuntimeLaunch> {
    let path = runtime_settings_path(data_dir);
    if !path.is_file() {
        return None;
    }
    let file = load_runtime_settings_file(data_dir);
    let cfg = effective_runtime_config_for(&file, provider.id(), project_id);
    if cfg.is_empty() {
        return None;
    }
    let caps = capabilities_for_provider(provider);
    let reserved = reserved_env_vars_for_provider(provider);
    let command = cfg
        .command
        .filter(|cmd| caps.command_supported && validate_command(cmd).is_ok());
    let config_dir = cfg.config_dir.and_then(|raw| {
        if !caps.config_dir_supported
            || has_disallowed_path_components(&raw)
            || (!raw.starts_with('/') && !raw.starts_with("~/"))
            || raw == "/"
            || raw == "~/"
        {
            return None;
        }
        let expanded = expand_user_path(&raw, home_dir);
        (!has_symlink_under(home_dir, &expanded)).then_some(expanded)
    });
    let args: Vec<String> = if caps.args_supported && validate_args(&cfg.args, &caps).is_empty() {
        cfg.args
    } else {
        Vec::new()
    };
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
    if command.is_none() && config_dir.is_none() && args.is_empty() && env.is_empty() {
        return None;
    }
    Some(ResolvedRuntimeLaunch {
        command,
        config_dir,
        profile_dir_env: provider.descriptor().account_env.profile_dir.env_var_name(),
        args,
        env,
        args_supported: caps.args_supported,
        config_dir_supported: caps.config_dir_supported,
    })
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

pub fn current_host_id() -> String {
    if let Ok(raw) = std::env::var("AFDESK_HOST_ID") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(raw) = std::env::var("HOSTNAME") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "local".to_string()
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
        env.insert("MY_NOTE".to_string(), "sk-proj-verysecretvalue".to_string());
        env.insert("SAFE_FLAG".to_string(), "enabled".to_string());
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
        assert!(issues.iter().any(|i| i.key.as_deref() == Some("AF_SECRET_MODE") && i.code == "reserved_env_var"));
        assert!(
            issues
                .iter()
                .any(|i| i.key.as_deref() == Some("CUSTOM_API_KEY")
                    && i.code == "secret_env_var_forbidden")
        );
        assert!(
            issues
                .iter()
                .any(|i| i.key.as_deref() == Some("MY_NOTE")
                    && i.code == "secret_env_value_forbidden")
        );
        assert!(!issues.iter().any(|i| i.key.as_deref() == Some("SAFE_FLAG")));
        let serialized = serde_json::to_string(&issues).unwrap();
        assert!(!serialized.contains("super-secret-value-123"));
        assert!(!serialized.contains("sk-proj-verysecretvalue"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn enforces_capability_flags_and_path_conflicts() {
        let tmp = std::env::temp_dir().join(format!("af-rt-cap-{}", uuid::Uuid::new_v4()));
        let home = tmp.join("home");
        fs::create_dir_all(&home).unwrap();

        let agy_caps = capabilities_for_provider(SupportedProvider::Agy);
        assert!(!agy_caps.config_dir_supported);
        assert!(!agy_caps.args_supported);
        assert!(agy_caps.exact_profile_dir_required);

        let agy_cfg = ProviderRuntimeConfig {
            config_dir: Some("~/.agy-custom".to_string()),
            args: vec!["--verbose".to_string()],
            ..ProviderRuntimeConfig::default()
        };
        let overrides = BTreeMap::new();
        let other_cfg = BTreeMap::new();
        let agy_ctx = RuntimeValidationContext {
            provider: SupportedProvider::Agy,
            data_dir: &tmp,
            home_dir: &home,
            host_kind: "local_mac",
            accounts: &[],
            account_dir_overrides: &overrides,
            other_provider_config_dirs: &other_cfg,
        };
        let agy_issues = validate_runtime_config(&agy_cfg, &agy_ctx);
        assert!(
            agy_issues
                .iter()
                .any(|i| i.code == "config_dir_unsupported")
        );
        assert!(
            agy_issues
                .iter()
                .any(|i| i.code == "extra_args_unsupported")
        );

        let accounts = vec![
            mk_account("acct-1", "codex", "업무", Some("profiles/shared")),
            mk_account("acct-2", "codex", "개인", Some("profiles/shared/nested")),
        ];
        let mut codex_overrides = BTreeMap::new();
        codex_overrides.insert("acct-1".to_string(), "profiles/shared".to_string());
        let codex_ctx = RuntimeValidationContext {
            provider: SupportedProvider::Codex,
            data_dir: &tmp,
            home_dir: &home,
            host_kind: "local_mac",
            accounts: &accounts,
            account_dir_overrides: &codex_overrides,
            other_provider_config_dirs: &other_cfg,
        };
        let codex_issues = validate_runtime_config(&ProviderRuntimeConfig::default(), &codex_ctx);
        assert!(
            codex_issues
                .iter()
                .any(|i| i.code == "account_dir_conflict")
        );

        let conflict_with_config = validate_runtime_config(
            &ProviderRuntimeConfig {
                config_dir: Some(format!("{}/profiles/shared", tmp.display())),
                ..ProviderRuntimeConfig::default()
            },
            &codex_ctx,
        );
        assert!(
            conflict_with_config
                .iter()
                .any(|i| i.code == "config_account_dir_conflict")
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_forbidden_and_secret_args_and_inserts_before_separator() {
        let caps = capabilities_for_provider(SupportedProvider::Codex);
        let issues = validate_args(
            &[
                "--dangerously-skip-permissions".to_string(),
                "--api-key=abc".to_string(),
                "sk-ant-secret".to_string(),
                "--model-flag".to_string(),
            ],
            &caps,
        );
        assert!(issues.iter().any(|i| i.code == "forbidden_arg_flag"));
        assert!(
            issues
                .iter()
                .filter(|i| i.code == "secret_arg_forbidden")
                .count()
                == 2
        );

        let mut argv = vec!["exec".to_string(), "--".to_string(), "hello".to_string()];
        insert_runtime_args(&mut argv, &["--color".to_string(), "never".to_string()]);
        assert_eq!(argv, vec!["exec", "--color", "never", "--", "hello"]);
    }

    #[test]
    fn merges_project_override_over_global_and_filters_on_load() {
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
                    ("GLOBAL_FLAG".to_string(), "1".to_string()),
                    ("HOME".to_string(), "/bad".to_string()),
                ]),
                config_dir: None,
            },
        );
        let mut proj = BTreeMap::new();
        proj.insert(
            "codex".to_string(),
            ProviderRuntimeConfig {
                env: BTreeMap::from([("PROJ_FLAG".to_string(), "2".to_string())]),
                ..ProviderRuntimeConfig::default()
            },
        );
        file.projects.insert("p-1".to_string(), proj);
        save_runtime_settings_file(&tmp, &mut file, "local_mac").unwrap();

        let resolved = resolve_runtime_launch(&tmp, &home, SupportedProvider::Codex, Some("p-1"))
            .expect("resolved runtime launch");
        assert_eq!(resolved.command.as_deref(), Some("/usr/local/bin/codex"));
        assert_eq!(resolved.args, vec!["--color", "never"]);
        assert_eq!(
            resolved.env.get("GLOBAL_FLAG").map(String::as_str),
            Some("1")
        );
        assert_eq!(resolved.env.get("PROJ_FLAG").map(String::as_str), Some("2"));
        assert!(!resolved.env.contains_key("HOME"));
        let _ = fs::remove_dir_all(&tmp);
    }
}
