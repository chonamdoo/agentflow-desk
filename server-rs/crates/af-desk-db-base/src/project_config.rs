use std::fs;
use std::path::{Component, Path};

use af_skill_bundle::SkillBundleError;
use af_skill_bundle::fs_no_follow::read_opened_regular_no_follow;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use crate::settings::KNOWN_PROVIDER_IDS as ALLOWED_PROVIDERS;

pub const MAX_PROJECT_CONFIG_BYTES: usize = 256 * 1024;
pub const CHECK_DEFAULT_TIMEOUT_SEC: u64 = 600;
pub const CHECK_MAX_TIMEOUT_SEC: u64 = 3600;
pub const MAX_PROJECT_CHECKS: usize = 20;
pub const MAX_CHECK_COMMAND_LEN: usize = 2000;
pub const MAX_PROJECT_SETUP_FILES: usize = 32;

const CANONICAL_TOP_KEYS: &[&str] = &[
    "setup",
    "setupFiles",
    "devServer",
    "defaultProvider",
    "checks",
];
const TOP_KEY_ALIASES: &[(&str, &str)] = &[
    ("check", "checks"),
    ("check_commands", "checks"),
    ("checkcommands", "checks"),
    ("verify", "checks"),
    ("test", "checks"),
    ("tests", "checks"),
    ("provider", "defaultProvider"),
    ("default_provider", "defaultProvider"),
    ("agent", "defaultProvider"),
    ("devserver", "devServer"),
    ("dev_server", "devServer"),
    ("server", "devServer"),
    ("dev", "devServer"),
    ("setup_commands", "setup"),
    ("setupcommands", "setup"),
    ("setup_files", "setupFiles"),
    ("setupfiles", "setupFiles"),
    ("init", "setup"),
    ("install", "setup"),
];

const DEV_SERVER_KEYS: &[&str] = &["command", "port", "cwd"];
const DEV_SERVER_ALIASES: &[(&str, &str)] = &[
    ("cmd", "command"),
    ("dir", "cwd"),
    ("directory", "cwd"),
    ("workdir", "cwd"),
];

const CHECK_KEYS: &[&str] = &["command", "timeoutSec"];
const CHECK_ALIASES: &[(&str, &str)] = &[
    ("cmd", "command"),
    ("timeout", "timeoutSec"),
    ("timeout_sec", "timeoutSec"),
    ("timeoutsec", "timeoutSec"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevServerSpec {
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Dev-server entry accepted as either a command string or a full definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DevServerConfig {
    Command(String),
    Spec(DevServerSpec),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCheckSpec {
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_sec: Option<u64>,
}

/// Verification check entry accepted as either a command string or an object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProjectCheckConfig {
    Command(String),
    Spec(ProjectCheckSpec),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    #[serde(default)]
    pub setup: Vec<String>,
    #[serde(default)]
    pub setup_files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev_server: Option<DevServerConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_provider: Option<String>,
    #[serde(default)]
    pub checks: Vec<ProjectCheckConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfigDiagnostic {
    pub path: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// Full diagnostic report from reading and validating a project's config file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfigDiagnostics {
    pub exists: bool,
    pub path: String,
    pub valid: bool,
    pub errors: Vec<ProjectConfigDiagnostic>,
    pub warnings: Vec<ProjectConfigDiagnostic>,
    pub config: Option<ProjectConfig>,
}

enum ProbeResult {
    Missing,
    Ready(String),
    Error(ProjectConfigDiagnostic),
}

pub fn project_config_schema_summary() -> Value {
    json!({
        "file": ".codeden/project.json",
        "fallbackFile": ".agentflow/project.json",
        "maxBytes": MAX_PROJECT_CONFIG_BYTES,
        "description": "Repository-level CodeDen configuration placed at .codeden/project.json.",
        "fields": {
            "setup": {
                "type": "string[]",
                "required": false,
                "default": [],
                "description": "Shell commands run in order in every new worktree after creation (each non-empty string)."
            },
            "setupFiles": {
                "type": "string[]",
                "required": false,
                "default": [],
                "maxItems": MAX_PROJECT_SETUP_FILES,
                "description": "Optional non-secret relative files copied into new worktrees when Class B setup copy is enabled. Secret filenames, symlinks, '..' traversal, protected directories, and oversized files are rejected."
            },
            "devServer": {
                "type": "string | { command: string, port?: integer (1..65535), cwd?: string }",
                "required": false,
                "description": "Dev server command string or object with command, optional port (1..65535), and optional relative cwd."
            },
            "defaultProvider": {
                "type": "enum",
                "required": false,
                "allowedValues": ALLOWED_PROVIDERS,
                "description": "Default agent provider for new sessions in this project unless overridden in project settings."
            },
            "checks": {
                "type": "(string | { command: string, timeoutSec?: integer (1..3600) })[]",
                "required": false,
                "default": [],
                "maxItems": MAX_PROJECT_CHECKS,
                "defaultTimeoutSec": CHECK_DEFAULT_TIMEOUT_SEC,
                "maxTimeoutSec": CHECK_MAX_TIMEOUT_SEC,
                "maxCommandLength": MAX_CHECK_COMMAND_LEN,
                "description": "Verification commands run after each turn when 'Keep going until checks pass' is enabled."
            }
        },
        "example": {
            "setup": ["pnpm install"],
            "devServer": {
                "command": "pnpm dev",
                "port": 5173
            },
            "defaultProvider": af_protocol::providers::DEFAULT_BOT_PROVIDER_ID,
            "checks": [
                "pnpm typecheck",
                {
                    "command": "pnpm test",
                    "timeoutSec": 900
                }
            ]
        }
    })
}

pub fn diagnose_project_config(project_path: &Path) -> ProjectConfigDiagnostics {
    let candidates = [
        (".codeden", ".codeden/project.json"),
        (".agentflow", ".agentflow/project.json"),
    ];
    for (dir_name, rel_path) in candidates {
        match read_bounded_config_file(project_path, dir_name, rel_path) {
            ProbeResult::Missing => continue,
            ProbeResult::Error(err) => {
                return ProjectConfigDiagnostics {
                    exists: err.code != "not_a_directory",
                    path: rel_path.to_string(),
                    valid: false,
                    errors: vec![err],
                    warnings: Vec::new(),
                    config: None,
                };
            }
            ProbeResult::Ready(raw) => {
                return validate_project_config_str(&raw, rel_path);
            }
        }
    }

    ProjectConfigDiagnostics {
        exists: false,
        path: ".codeden/project.json".to_string(),
        valid: true,
        errors: Vec::new(),
        warnings: Vec::new(),
        config: None,
    }
}

pub fn validate_project_config_str(raw: &str, rel_path: &str) -> ProjectConfigDiagnostics {
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(val) => val,
        Err(err) => {
            let line = err.line();
            let column = err.column();
            return ProjectConfigDiagnostics {
                exists: true,
                path: rel_path.to_string(),
                valid: false,
                errors: vec![ProjectConfigDiagnostic {
                    path: "$".to_string(),
                    code: "json_syntax_error".to_string(),
                    message: format!("Invalid JSON syntax at line {line}, column {column}: {err}"),
                    line: Some(line),
                    column: Some(column),
                    expected: Some("valid JSON object".to_string()),
                    suggestion: None,
                }],
                warnings: Vec::new(),
                config: None,
            };
        }
    };

    let Some(obj) = parsed.as_object() else {
        return ProjectConfigDiagnostics {
            exists: true,
            path: rel_path.to_string(),
            valid: false,
            errors: vec![ProjectConfigDiagnostic {
                path: "$".to_string(),
                code: "invalid_type".to_string(),
                message: format!(
                    "Root value must be a JSON object, got {}",
                    json_type_name(&parsed)
                ),
                line: None,
                column: None,
                expected: Some("object".to_string()),
                suggestion: None,
            }],
            warnings: Vec::new(),
            config: None,
        };
    };

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut config = ProjectConfig::default();

    for key in obj.keys() {
        if !CANONICAL_TOP_KEYS.contains(&key.as_str()) {
            warnings.push(unknown_key_warning(
                key,
                key,
                CANONICAL_TOP_KEYS,
                TOP_KEY_ALIASES,
            ));
        }
    }

    if let Some(val) = obj.get("setup") {
        config.setup = validate_setup(val, &mut errors);
    }
    if let Some(val) = obj.get("setupFiles") {
        config.setup_files = validate_setup_files(val, &mut warnings);
    }
    if let Some(val) = obj.get("devServer") {
        config.dev_server = validate_dev_server(val, &mut errors, &mut warnings);
    }
    if let Some(val) = obj.get("defaultProvider") {
        config.default_provider = validate_default_provider(val, &mut errors);
    }
    if let Some(val) = obj.get("checks") {
        config.checks = validate_checks(val, &mut errors, &mut warnings);
    }

    let valid = errors.is_empty();
    ProjectConfigDiagnostics {
        exists: true,
        path: rel_path.to_string(),
        valid,
        errors,
        warnings,
        config: if valid { Some(config) } else { None },
    }
}

fn read_bounded_config_file(project_path: &Path, dir_name: &str, rel_path: &str) -> ProbeResult {
    let dir_path = project_path.join(dir_name);
    let dir_meta = match fs::symlink_metadata(&dir_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ProbeResult::Missing,
        Err(err) => {
            return ProbeResult::Error(io_error_diag(
                rel_path,
                &format!("Cannot inspect directory '{dir_name}': {err}"),
            ));
        }
    };
    if dir_meta.file_type().is_symlink() {
        return ProbeResult::Error(symlink_error_diag(rel_path, dir_name));
    }
    if !dir_meta.is_dir() {
        return ProbeResult::Error(ProjectConfigDiagnostic {
            path: rel_path.to_string(),
            code: "not_a_directory".to_string(),
            message: format!("Expected '{dir_name}' to be a directory"),
            line: None,
            column: None,
            expected: Some("directory".to_string()),
            suggestion: None,
        });
    }

    let file_path = dir_path.join("project.json");
    let file_meta = match fs::symlink_metadata(&file_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ProbeResult::Missing,
        Err(err) => {
            return ProbeResult::Error(io_error_diag(
                rel_path,
                &format!("Cannot inspect '{rel_path}': {err}"),
            ));
        }
    };
    if file_meta.file_type().is_symlink() {
        return ProbeResult::Error(symlink_error_diag(rel_path, rel_path));
    }
    if !file_meta.is_file() {
        return ProbeResult::Error(ProjectConfigDiagnostic {
            path: rel_path.to_string(),
            code: "not_a_file".to_string(),
            message: format!("Expected '{rel_path}' to be a regular file"),
            line: None,
            column: None,
            expected: Some("regular file".to_string()),
            suggestion: None,
        });
    }
    if file_meta.len() > MAX_PROJECT_CONFIG_BYTES as u64 {
        return ProbeResult::Error(too_large_diag(rel_path, file_meta.len()));
    }

    let buf = match read_opened_regular_no_follow(&file_path, MAX_PROJECT_CONFIG_BYTES as u64) {
        Ok(bytes) => bytes,
        Err(SkillBundleError::Rejected {
            code: "file_too_large",
            ..
        }) => {
            return ProbeResult::Error(too_large_diag(
                rel_path,
                MAX_PROJECT_CONFIG_BYTES as u64 + 1,
            ));
        }
        Err(SkillBundleError::Rejected {
            code: "non_regular_file",
            ..
        }) => {
            return ProbeResult::Error(ProjectConfigDiagnostic {
                path: rel_path.to_string(),
                code: "not_a_file".to_string(),
                message: format!("Expected '{rel_path}' to be a regular file"),
                line: None,
                column: None,
                expected: Some("regular file".to_string()),
                suggestion: None,
            });
        }
        Err(err) => {
            return ProbeResult::Error(io_error_diag(
                rel_path,
                &format!("Cannot read '{rel_path}': {err}"),
            ));
        }
    };

    match String::from_utf8(buf) {
        Ok(text) => ProbeResult::Ready(text),
        Err(err) => ProbeResult::Error(ProjectConfigDiagnostic {
            path: rel_path.to_string(),
            code: "invalid_utf8".to_string(),
            message: format!("File '{rel_path}' is not valid UTF-8: {err}"),
            line: None,
            column: None,
            expected: Some("UTF-8 encoded JSON".to_string()),
            suggestion: None,
        }),
    }
}

fn symlink_error_diag(rel_path: &str, target_label: &str) -> ProjectConfigDiagnostic {
    ProjectConfigDiagnostic {
        path: rel_path.to_string(),
        code: "symlink_rejected".to_string(),
        message: format!("Refusing to follow symlink at '{target_label}'"),
        line: None,
        column: None,
        expected: Some("regular non-symlink path".to_string()),
        suggestion: None,
    }
}

fn too_large_diag(rel_path: &str, actual_bytes: u64) -> ProjectConfigDiagnostic {
    ProjectConfigDiagnostic {
        path: rel_path.to_string(),
        code: "file_too_large".to_string(),
        message: format!(
            "File '{rel_path}' is {actual_bytes} bytes, exceeding the {MAX_PROJECT_CONFIG_BYTES}-byte limit"
        ),
        line: None,
        column: None,
        expected: Some(format!("<= {MAX_PROJECT_CONFIG_BYTES} bytes")),
        suggestion: None,
    }
}

fn io_error_diag(rel_path: &str, message: &str) -> ProjectConfigDiagnostic {
    ProjectConfigDiagnostic {
        path: rel_path.to_string(),
        code: "io_error".to_string(),
        message: message.to_string(),
        line: None,
        column: None,
        expected: None,
        suggestion: None,
    }
}

fn validate_setup(val: &Value, errors: &mut Vec<ProjectConfigDiagnostic>) -> Vec<String> {
    let Some(items) = val.as_array() else {
        errors.push(type_error(
            "setup",
            "Field 'setup' must be an array of non-empty strings",
            "array<string>",
            val,
        ));
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let item_path = format!("setup[{idx}]");
        match item.as_str() {
            Some(s) if !s.trim().is_empty() => out.push(s.to_string()),
            Some(_) => errors.push(value_error(
                &item_path,
                &format!("Field '{item_path}' must be a non-empty string"),
                "non-empty string",
            )),
            None => errors.push(type_error(
                &item_path,
                &format!("Field '{item_path}' must be a non-empty string"),
                "non-empty string",
                item,
            )),
        }
    }
    out
}

fn validate_setup_files(val: &Value, errors: &mut Vec<ProjectConfigDiagnostic>) -> Vec<String> {
    let Some(items) = val.as_array() else {
        errors.push(type_error(
            "setupFiles",
            "Field 'setupFiles' must be an array of non-empty relative paths",
            "array<string>",
            val,
        ));
        return Vec::new();
    };
    if items.len() > MAX_PROJECT_SETUP_FILES {
        errors.push(ProjectConfigDiagnostic {
            path: "setupFiles".to_string(),
            code: "too_many_items".to_string(),
            message: format!(
                "Field 'setupFiles' has {} entries, exceeding the maximum of {MAX_PROJECT_SETUP_FILES}",
                items.len()
            ),
            line: None,
            column: None,
            expected: Some(format!("at most {MAX_PROJECT_SETUP_FILES} setup files")),
            suggestion: None,
        });
    }
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let item_path = format!("setupFiles[{idx}]");
        let Some(raw) = item.as_str() else {
            errors.push(type_error(
                &item_path,
                &format!("Field '{item_path}' must be a non-empty relative path"),
                "relative path without '..'",
                item,
            ));
            continue;
        };
        let invalid = raw.is_empty()
            || !raw.is_ascii()
            || raw != raw.trim()
            || raw.starts_with('/')
            || raw.starts_with('\\')
            || raw.contains('\\')
            || raw.chars().any(char::is_control)
            || Path::new(raw).is_absolute()
            || Path::new(raw).components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            });
        if invalid {
            errors.push(value_error(
                &item_path,
                &format!(
                    "Field '{item_path}' must be a relative path inside the project without '..'"
                ),
                "relative path without '..'",
            ));
            continue;
        }
        out.push(raw.to_string());
    }
    out
}

fn validate_dev_server(
    val: &Value,
    errors: &mut Vec<ProjectConfigDiagnostic>,
    warnings: &mut Vec<ProjectConfigDiagnostic>,
) -> Option<DevServerConfig> {
    if let Some(s) = val.as_str() {
        if s.trim().is_empty() {
            errors.push(value_error(
                "devServer",
                "Field 'devServer' must be a non-empty string or an object",
                "non-empty string or { command, port?, cwd? }",
            ));
            return None;
        }
        return Some(DevServerConfig::Command(s.to_string()));
    }

    let Some(obj) = val.as_object() else {
        errors.push(type_error(
            "devServer",
            "Field 'devServer' must be a non-empty string or a { command, port?, cwd? } object",
            "string | { command: string, port?: integer (1..65535), cwd?: string }",
            val,
        ));
        return None;
    };

    for key in obj.keys() {
        if !DEV_SERVER_KEYS.contains(&key.as_str()) {
            warnings.push(unknown_key_warning(
                &format!("devServer.{key}"),
                key,
                DEV_SERVER_KEYS,
                DEV_SERVER_ALIASES,
            ));
        }
    }

    let command = validate_required_non_empty_string(obj, "devServer.command", "command", errors);
    let port = validate_optional_bounded_u64(obj, "port", "devServer.port", 65535, errors)
        .and_then(|n| u16::try_from(n).ok());
    let cwd = validate_optional_string(obj, "devServer.cwd", "cwd", errors).and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            errors.push(value_error(
                "devServer.cwd",
                "Field 'devServer.cwd' must be a non-empty relative path",
                "relative path inside project",
            ));
            return None;
        }
        if raw.starts_with('/')
            || raw.starts_with('\\')
            || Path::new(trimmed).is_absolute()
            || Path::new(trimmed)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            errors.push(value_error(
                "devServer.cwd",
                "Field 'devServer.cwd' must be a relative path inside the project without '..'",
                "relative path without '..'",
            ));
            return None;
        }
        Some(trimmed.to_string())
    });

    command.map(|cmd| {
        DevServerConfig::Spec(DevServerSpec {
            command: cmd,
            port,
            cwd,
        })
    })
}

fn validate_default_provider(
    val: &Value,
    errors: &mut Vec<ProjectConfigDiagnostic>,
) -> Option<String> {
    let Some(s) = val.as_str() else {
        errors.push(type_error(
            "defaultProvider",
            &format!(
                "Field 'defaultProvider' must be a string (allowed: {})",
                ALLOWED_PROVIDERS.join(", ")
            ),
            &format!("one of: {}", ALLOWED_PROVIDERS.join(", ")),
            val,
        ));
        return None;
    };
    if !ALLOWED_PROVIDERS.contains(&s) {
        errors.push(ProjectConfigDiagnostic {
            path: "defaultProvider".to_string(),
            code: "invalid_enum".to_string(),
            message: format!(
                "Invalid 'defaultProvider' value '{s}'; allowed values: {}",
                ALLOWED_PROVIDERS.join(", ")
            ),
            line: None,
            column: None,
            expected: Some(format!("one of: {}", ALLOWED_PROVIDERS.join(", "))),
            suggestion: suggest_key(s, ALLOWED_PROVIDERS, &[]).map(ToString::to_string),
        });
        return None;
    }
    Some(s.to_string())
}

fn validate_checks(
    val: &Value,
    errors: &mut Vec<ProjectConfigDiagnostic>,
    warnings: &mut Vec<ProjectConfigDiagnostic>,
) -> Vec<ProjectCheckConfig> {
    let Some(items) = val.as_array() else {
        errors.push(type_error(
            "checks",
            "Field 'checks' must be an array of command strings or { command, timeoutSec? } objects",
            "array<string | { command: string, timeoutSec?: integer (1..3600) }>",
            val,
        ));
        return Vec::new();
    };
    if items.len() > MAX_PROJECT_CHECKS {
        errors.push(ProjectConfigDiagnostic {
            path: "checks".to_string(),
            code: "too_many_items".to_string(),
            message: format!(
                "Field 'checks' has {} entries, exceeding the maximum of {MAX_PROJECT_CHECKS}",
                items.len()
            ),
            line: None,
            column: None,
            expected: Some(format!("at most {MAX_PROJECT_CHECKS} checks")),
            suggestion: None,
        });
    }

    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let item_path = format!("checks[{idx}]");
        if let Some(s) = item.as_str() {
            if let Some(trimmed) = validate_check_command_str(s, &item_path, errors) {
                out.push(ProjectCheckConfig::Command(trimmed));
            }
            continue;
        }
        let Some(obj) = item.as_object() else {
            errors.push(type_error(
                &item_path,
                &format!(
                    "Field '{item_path}' must be a command string or a {{ command, timeoutSec? }} object"
                ),
                "string | { command: string, timeoutSec?: integer (1..3600) }",
                item,
            ));
            continue;
        };
        for key in obj.keys() {
            if !CHECK_KEYS.contains(&key.as_str()) {
                warnings.push(unknown_key_warning(
                    &format!("{item_path}.{key}"),
                    key,
                    CHECK_KEYS,
                    CHECK_ALIASES,
                ));
            }
        }
        let command = match obj.get("command") {
            Some(cmd_val) => match cmd_val.as_str() {
                Some(s) => validate_check_command_str(s, &format!("{item_path}.command"), errors),
                None => {
                    errors.push(type_error(
                        &format!("{item_path}.command"),
                        &format!("Field '{item_path}.command' must be a non-empty string"),
                        "non-empty string (1..=2000 chars)",
                        cmd_val,
                    ));
                    None
                }
            },
            None => {
                errors.push(value_error(
                    &format!("{item_path}.command"),
                    &format!("Field '{item_path}.command' is required"),
                    "non-empty string (1..=2000 chars)",
                ));
                None
            }
        };
        let timeout_sec = validate_optional_bounded_u64(
            obj,
            "timeoutSec",
            &format!("{item_path}.timeoutSec"),
            CHECK_MAX_TIMEOUT_SEC,
            errors,
        );
        if let Some(cmd) = command {
            out.push(ProjectCheckConfig::Spec(ProjectCheckSpec {
                command: cmd,
                timeout_sec,
            }));
        }
    }
    out
}

fn validate_check_command_str(
    raw: &str,
    path: &str,
    errors: &mut Vec<ProjectConfigDiagnostic>,
) -> Option<String> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len == 0 || len > MAX_CHECK_COMMAND_LEN {
        errors.push(value_error(
            path,
            &format!(
                "Field '{path}' must be a non-empty string of at most {MAX_CHECK_COMMAND_LEN} characters"
            ),
            &format!("non-empty string (1..={MAX_CHECK_COMMAND_LEN} chars)"),
        ));
        return None;
    }
    Some(trimmed.to_string())
}

fn validate_required_non_empty_string(
    obj: &Map<String, Value>,
    path: &str,
    key: &str,
    errors: &mut Vec<ProjectConfigDiagnostic>,
) -> Option<String> {
    match obj.get(key) {
        Some(v) => match v.as_str() {
            Some(s) if !s.trim().is_empty() => Some(s.to_string()),
            Some(_) => {
                errors.push(value_error(
                    path,
                    &format!("Field '{path}' must be a non-empty string"),
                    "non-empty string",
                ));
                None
            }
            None => {
                errors.push(type_error(
                    path,
                    &format!("Field '{path}' must be a non-empty string"),
                    "non-empty string",
                    v,
                ));
                None
            }
        },
        None => {
            errors.push(value_error(
                path,
                &format!("Field '{path}' is required"),
                "non-empty string",
            ));
            None
        }
    }
}

fn validate_optional_string(
    obj: &Map<String, Value>,
    path: &str,
    key: &str,
    errors: &mut Vec<ProjectConfigDiagnostic>,
) -> Option<String> {
    let val = obj.get(key)?;
    match val.as_str() {
        Some(s) => Some(s.to_string()),
        None => {
            errors.push(type_error(
                path,
                &format!("Field '{path}' must be a string"),
                "string",
                val,
            ));
            None
        }
    }
}

fn validate_optional_bounded_u64(
    obj: &Map<String, Value>,
    key: &str,
    path: &str,
    max: u64,
    errors: &mut Vec<ProjectConfigDiagnostic>,
) -> Option<u64> {
    let val = obj.get(key)?;
    let expected = format!("integer between 1 and {max}");
    if let Some(n) = val.as_u64() {
        if (1..=max).contains(&n) {
            return Some(n);
        }
        errors.push(value_error(
            path,
            &format!("Field '{path}' must be between 1 and {max} (got {n})"),
            &expected,
        ));
        return None;
    }
    if let Some(n) = val.as_i64() {
        errors.push(value_error(
            path,
            &format!("Field '{path}' must be between 1 and {max} (got {n})"),
            &expected,
        ));
        return None;
    }
    errors.push(type_error(
        path,
        &format!("Field '{path}' must be an integer between 1 and {max}"),
        &expected,
        val,
    ));
    None
}

fn type_error(
    path: &str,
    message: &str,
    expected: &str,
    actual: &Value,
) -> ProjectConfigDiagnostic {
    ProjectConfigDiagnostic {
        path: path.to_string(),
        code: "invalid_type".to_string(),
        message: format!("{message} (got {})", json_type_name(actual)),
        line: None,
        column: None,
        expected: Some(expected.to_string()),
        suggestion: None,
    }
}

fn value_error(path: &str, message: &str, expected: &str) -> ProjectConfigDiagnostic {
    ProjectConfigDiagnostic {
        path: path.to_string(),
        code: "invalid_value".to_string(),
        message: message.to_string(),
        line: None,
        column: None,
        expected: Some(expected.to_string()),
        suggestion: None,
    }
}

fn unknown_key_warning(
    path: &str,
    key: &str,
    canonical_keys: &[&'static str],
    aliases: &[(&str, &'static str)],
) -> ProjectConfigDiagnostic {
    let suggestion = suggest_key(key, canonical_keys, aliases);
    let message = match suggestion {
        Some(target) => format!("Unknown key '{key}'; did you mean '{target}'?"),
        None => format!(
            "Unknown key '{key}' is ignored (supported keys: {})",
            canonical_keys.join(", ")
        ),
    };
    ProjectConfigDiagnostic {
        path: path.to_string(),
        code: "unknown_key".to_string(),
        message,
        line: None,
        column: None,
        expected: None,
        suggestion: suggestion.map(ToString::to_string),
    }
}

fn suggest_key(
    key: &str,
    canonical_keys: &[&'static str],
    aliases: &[(&str, &'static str)],
) -> Option<&'static str> {
    let lower = key.to_ascii_lowercase();
    for (alias, target) in aliases {
        if *alias == lower {
            return Some(*target);
        }
    }

    let mut best: Option<(&'static str, usize)> = None;
    for &candidate in canonical_keys {
        let dist = damerau_levenshtein(&lower, &candidate.to_ascii_lowercase());
        if dist <= 2 {
            match best {
                Some((_, best_dist)) if dist >= best_dist => {}
                _ => best = Some((candidate, dist)),
            }
        }
    }
    best.map(|(candidate, _)| candidate)
}

fn damerau_levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let n = a_chars.len();
    let m = b_chars.len();
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    if n.abs_diff(m) > 2 {
        return n.abs_diff(m);
    }

    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }

    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a_chars[i - 1] != b_chars[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1
                && j > 1
                && a_chars[i - 1] == b_chars[j - 2]
                && a_chars[i - 2] == b_chars[j - 1]
            {
                val = val.min(dp[i - 2][j - 2] + cost);
            }
            dp[i][j] = val;
        }
    }
    dp[n][m]
}

fn json_type_name(val: &Value) -> &'static str {
    match val {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
