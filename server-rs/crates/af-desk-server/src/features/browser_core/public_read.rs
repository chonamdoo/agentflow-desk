use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use url::Url;

use super::policy::{PolicyError, reject_credential_tool, validate_ssrf_url};
use super::sanitizer::{
    MAX_SANITIZE_PASSES, canonicalize_http_origin, sanitize_untrusted_web_body_with_passes,
};

pub const MAX_PUBLIC_SITES_PER_BOT: usize = 32;
pub const MAX_PATH_PATTERNS: usize = 32;
pub const MAX_SCHEMA_FIELDS: usize = 16;
pub const MAX_SELECTOR_LEN: usize = 256;
pub const MAX_EXTRACTED_ITEMS: usize = 100;
pub const MAX_FIELD_VALUE_LEN: usize = 2048;
pub const MAX_RATE_LIMIT_CALLS: u32 = 1000;
pub const MAX_RATE_LIMIT_WINDOW_SECS: u64 = 86_400;
pub const DEFAULT_SESSION_TTL_SECS: u64 = 3_600;
pub const MAX_SESSION_TTL_SECS: u64 = 7 * 86_400;
pub const DEFAULT_HANDOFF_TIMEOUT_SECS: u64 = 300;
pub const MAX_HANDOFF_TIMEOUT_SECS: u64 = 900;

const MUTATING_ACTIONS: [&str; 12] = [
    "browser_click",
    "browser_type",
    "click",
    "type",
    "submit",
    "form_submit",
    "upload",
    "file_upload",
    "download",
    "mutate",
    "post",
    "delete",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicReadAction {
    List,
    Detail,
}

impl PublicReadAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Detail => "detail",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SiteRateLimit {
    pub max_calls: u32,
    pub window_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtractedFieldSpec {
    pub name: String,
    pub selector: String,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default = "default_max_len")]
    pub max_len: usize,
}

fn default_true() -> bool {
    true
}

fn default_max_len() -> usize {
    512
}

fn default_max_items() -> usize {
    50
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtractedFieldSchema {
    pub container_selector: String,
    #[serde(default)]
    pub item_selector: Option<String>,
    #[serde(default)]
    pub empty_state_selector: Option<String>,
    pub fields: Vec<ExtractedFieldSpec>,
    #[serde(default = "default_max_items")]
    pub max_items: usize,
}

fn default_session_ttl_secs() -> u64 {
    DEFAULT_SESSION_TTL_SECS
}

fn default_handoff_timeout_secs() -> u64 {
    DEFAULT_HANDOFF_TIMEOUT_SECS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebHandoffSitePolicy {
    pub enabled: bool,
    pub account_identity_selector: String,
    #[serde(default)]
    pub login_path_patterns: Vec<String>,
    #[serde(default)]
    pub allow_session_retention: bool,
    #[serde(default = "default_session_ttl_secs")]
    pub max_session_ttl_secs: u64,
    #[serde(default = "default_handoff_timeout_secs")]
    pub handoff_timeout_secs: u64,
    #[serde(default)]
    pub remote_logout_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicSitePolicy {
    pub site_id: String,
    pub origin: String,
    pub allowed_path_patterns: Vec<String>,
    pub allowed_read_actions: Vec<PublicReadAction>,
    pub extracted_field_schema: ExtractedFieldSchema,
    pub rate_limit: SiteRateLimit,
    #[serde(default)]
    pub automation_allowed: bool,
    #[serde(default)]
    pub handoff: Option<WebHandoffSitePolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PublicReadPolicyError {
    #[error(transparent)]
    Policy(#[from] PolicyError),
    #[error("mutating_action_forbidden: {action}")]
    MutatingActionForbidden { action: String },
    #[error("unknown_public_read_action: {action}")]
    UnknownAction { action: String },
    #[error("automation_not_verified: site {site_id} has unverified automation allowance")]
    AutomationNotVerified { site_id: String },
    #[error("invalid_site_policy: {reason}")]
    InvalidSitePolicy { reason: &'static str },
    #[error("action_not_allowed: {action}")]
    ActionNotAllowed { action: String },
    #[error("path_not_allowed: {path}")]
    PathNotAllowed { path: String },
    #[error("invalid_requested_fields: {reason}")]
    InvalidRequestedFields { reason: &'static str },
}

impl PublicReadPolicyError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Policy(err) => err.code(),
            Self::MutatingActionForbidden { .. } => "mutating_action_forbidden",
            Self::UnknownAction { .. } => "unknown_public_read_action",
            Self::AutomationNotVerified { .. } => "automation_not_verified",
            Self::InvalidSitePolicy { .. } => "invalid_site_policy",
            Self::ActionNotAllowed { .. } => "action_not_allowed",
            Self::PathNotAllowed { .. } => "path_not_allowed",
            Self::InvalidRequestedFields { .. } => "invalid_requested_fields",
        }
    }
}

pub fn parse_public_read_action(raw: &str) -> Result<PublicReadAction, PublicReadPolicyError> {
    reject_credential_tool(raw)?;
    let normalized = raw.trim().to_ascii_lowercase();
    if MUTATING_ACTIONS.contains(&normalized.as_str()) {
        return Err(PublicReadPolicyError::MutatingActionForbidden { action: normalized });
    }
    match normalized.as_str() {
        "list" => Ok(PublicReadAction::List),
        "detail" => Ok(PublicReadAction::Detail),
        _ => Err(PublicReadPolicyError::UnknownAction {
            action: raw.trim().to_string(),
        }),
    }
}

pub fn is_valid_site_identifier(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_valid_selector(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= MAX_SELECTOR_LEN
        && !trimmed.chars().any(char::is_control)
}

pub fn is_valid_path_pattern(pattern: &str) -> bool {
    if !pattern.starts_with('/')
        || pattern.len() > 256
        || pattern.contains("..")
        || pattern.contains("//")
        || pattern.contains('\\')
        || pattern.contains('?')
        || pattern.contains('#')
        || pattern.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let lower = pattern.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return false;
    }
    if let Some(prefix) = pattern.strip_suffix("/*") {
        !prefix.contains('*')
    } else {
        !pattern.contains('*')
    }
}

pub fn matches_allowed_path(url_path: &str, patterns: &[String]) -> bool {
    if !url_path.starts_with('/')
        || url_path.contains("..")
        || url_path.contains("//")
        || url_path.contains('\\')
        || url_path.chars().any(char::is_control)
    {
        return false;
    }
    let lower = url_path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return false;
    }
    patterns.iter().any(|pattern| {
        if !is_valid_path_pattern(pattern) {
            return false;
        }
        if let Some(prefix) = pattern.strip_suffix("/*") {
            let prefix_slash = format!("{prefix}/");
            url_path.starts_with(&prefix_slash) && url_path.len() > prefix_slash.len()
        } else {
            url_path == pattern
        }
    })
}

pub fn validate_public_site_policy(
    site: &PublicSitePolicy,
    allow_synthetic_origin: bool,
) -> Result<String, PublicReadPolicyError> {
    if !site.automation_allowed {
        return Err(PublicReadPolicyError::AutomationNotVerified {
            site_id: site.site_id.clone(),
        });
    }
    if !is_valid_site_identifier(&site.site_id) {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_site_id",
        });
    }
    let canonical_origin = if allow_synthetic_origin {
        let origin = canonicalize_http_origin(&site.origin).map_err(|_| {
            PublicReadPolicyError::InvalidSitePolicy {
                reason: "invalid_origin",
            }
        })?;
        let parsed =
            Url::parse(&site.origin).map_err(|_| PublicReadPolicyError::InvalidSitePolicy {
                reason: "invalid_origin",
            })?;
        if (parsed.path() != "/" && !parsed.path().is_empty())
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(PublicReadPolicyError::InvalidSitePolicy {
                reason: "origin_must_not_include_path",
            });
        }
        origin
    } else {
        let validated = validate_ssrf_url(&site.origin)?;
        let parsed =
            Url::parse(&validated.url).map_err(|_| PublicReadPolicyError::InvalidSitePolicy {
                reason: "invalid_origin",
            })?;
        if (parsed.path() != "/" && !parsed.path().is_empty())
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(PublicReadPolicyError::InvalidSitePolicy {
                reason: "origin_must_not_include_path",
            });
        }
        validated.origin
    };

    if site.allowed_path_patterns.is_empty() || site.allowed_path_patterns.len() > MAX_PATH_PATTERNS
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_path_patterns",
        });
    }
    if !site
        .allowed_path_patterns
        .iter()
        .all(|p| is_valid_path_pattern(p))
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_path_pattern_syntax",
        });
    }
    if site.allowed_read_actions.is_empty() {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "empty_allowed_read_actions",
        });
    }
    if site.rate_limit.max_calls == 0
        || site.rate_limit.max_calls > MAX_RATE_LIMIT_CALLS
        || site.rate_limit.window_secs == 0
        || site.rate_limit.window_secs > MAX_RATE_LIMIT_WINDOW_SECS
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_rate_limit",
        });
    }
    let schema = &site.extracted_field_schema;
    if !is_valid_selector(&schema.container_selector) {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_container_selector",
        });
    }
    if let Some(sel) = &schema.item_selector
        && !is_valid_selector(sel)
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_item_selector",
        });
    }
    if let Some(sel) = &schema.empty_state_selector
        && !is_valid_selector(sel)
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_empty_state_selector",
        });
    }
    if site.allowed_read_actions.contains(&PublicReadAction::List) && schema.item_selector.is_none()
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "list_action_requires_item_selector",
        });
    }
    if site.allowed_read_actions.contains(&PublicReadAction::List)
        && schema.empty_state_selector.is_none()
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "list_action_requires_empty_state_selector",
        });
    }
    if schema.max_items == 0 || schema.max_items > MAX_EXTRACTED_ITEMS {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_max_items",
        });
    }
    if schema.fields.is_empty() || schema.fields.len() > MAX_SCHEMA_FIELDS {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_schema_fields",
        });
    }
    let mut names = BTreeSet::new();
    for field in &schema.fields {
        if !is_valid_site_identifier(&field.name)
            || !names.insert(field.name.as_str())
            || !is_valid_selector(&field.selector)
            || field.max_len == 0
            || field.max_len > MAX_FIELD_VALUE_LEN
        {
            return Err(PublicReadPolicyError::InvalidSitePolicy {
                reason: "invalid_field_spec",
            });
        }
    }
    if let Some(handoff) = &site.handoff {
        validate_handoff_site_policy(handoff)?;
    }
    Ok(canonical_origin)
}

pub fn validate_handoff_site_policy(
    handoff: &WebHandoffSitePolicy,
) -> Result<(), PublicReadPolicyError> {
    if !is_valid_selector(&handoff.account_identity_selector) {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_handoff_account_selector",
        });
    }
    if handoff.login_path_patterns.len() > MAX_PATH_PATTERNS
        || !handoff
            .login_path_patterns
            .iter()
            .all(|p| is_valid_path_pattern(p))
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_handoff_login_path_patterns",
        });
    }
    if handoff.max_session_ttl_secs == 0 || handoff.max_session_ttl_secs > MAX_SESSION_TTL_SECS {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_handoff_session_ttl",
        });
    }
    if handoff.handoff_timeout_secs == 0 || handoff.handoff_timeout_secs > MAX_HANDOFF_TIMEOUT_SECS
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_handoff_timeout",
        });
    }
    if let Some(ref logout_path) = handoff.remote_logout_path
        && !is_valid_path_pattern(logout_path)
    {
        return Err(PublicReadPolicyError::InvalidSitePolicy {
            reason: "invalid_handoff_remote_logout_path",
        });
    }
    Ok(())
}

pub fn resolve_requested_fields<'a>(
    schema: &'a ExtractedFieldSchema,
    requested: Option<&[String]>,
) -> Result<Vec<&'a ExtractedFieldSpec>, PublicReadPolicyError> {
    match requested {
        None => Ok(schema.fields.iter().collect()),
        Some(list) => {
            if list.is_empty() || list.len() > MAX_SCHEMA_FIELDS {
                return Err(PublicReadPolicyError::InvalidRequestedFields {
                    reason: "requested_fields_out_of_bounds",
                });
            }
            let mut seen = BTreeSet::new();
            let mut out = Vec::with_capacity(list.len());
            for name in list {
                if !seen.insert(name.as_str()) {
                    return Err(PublicReadPolicyError::InvalidRequestedFields {
                        reason: "duplicate_requested_field",
                    });
                }
                let Some(spec) = schema.fields.iter().find(|f| f.name == *name) else {
                    return Err(PublicReadPolicyError::InvalidRequestedFields {
                        reason: "unknown_requested_field",
                    });
                };
                out.push(spec);
            }
            Ok(out)
        }
    }
}

pub fn parse_public_sites_from_scope_json(scope_json: Option<&str>) -> Vec<PublicSitePolicy> {
    let Some(raw) = scope_json else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    if val.get("enabled").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let Some(arr) = val.get("publicSites").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .take(MAX_PUBLIC_SITES_PER_BOT)
        .filter_map(|item| serde_json::from_value::<PublicSitePolicy>(item.clone()).ok())
        .collect()
}

pub fn sanitize_public_field_text(raw: &str, max_len: usize) -> Option<String> {
    let limit = max_len.min(MAX_FIELD_VALUE_LEN);
    let (sanitized, _, _) =
        sanitize_untrusted_web_body_with_passes(raw, limit, MAX_SANITIZE_PASSES).ok()?;
    Some(sanitized.trim().to_string())
}

pub fn detect_block_screen(
    http_status: Option<u16>,
    title: &str,
    text: &str,
) -> Option<&'static str> {
    if let Some(status) = http_status {
        match status {
            403 => return Some("http:403-forbidden"),
            429 => return Some("http:429-too-many-requests"),
            503 => return Some("http:503-service-unavailable"),
            _ => {}
        }
    }
    let title_lower = title.to_ascii_lowercase();
    let text_trimmed = text.trim();
    let short_body = text_trimmed.len() <= 1024;
    let text_lower = if short_body {
        text_trimmed.to_ascii_lowercase()
    } else {
        String::new()
    };
    for (needle, signal) in [
        ("access denied", "text:access-denied"),
        ("you have been blocked", "text:blocked"),
        ("request blocked", "text:request-blocked"),
        ("too many requests", "text:rate-limited"),
        ("automated access", "text:automated-access-blocked"),
    ] {
        if title_lower.contains(needle) || (short_body && text_lower.contains(needle)) {
            return Some(signal);
        }
    }
    None
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDomExtraction {
    pub container_found: bool,
    pub empty_state_found: bool,
    pub items: Vec<BTreeMap<String, Option<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractionOutcome {
    Ok(Vec<BTreeMap<String, String>>),
    Empty,
    SchemaDrift {
        reason: &'static str,
        missing_fields: Vec<String>,
    },
}

pub fn classify_extraction_outcome(
    action: PublicReadAction,
    schema: &ExtractedFieldSchema,
    selected_fields: &[&ExtractedFieldSpec],
    raw: RawDomExtraction,
) -> ExtractionOutcome {
    if !raw.container_found {
        return ExtractionOutcome::SchemaDrift {
            reason: "container_selector_missing",
            missing_fields: Vec::new(),
        };
    }
    if raw.items.is_empty() {
        if action == PublicReadAction::List {
            if schema.empty_state_selector.is_some() && raw.empty_state_found {
                return ExtractionOutcome::Empty;
            }
            return ExtractionOutcome::SchemaDrift {
                reason: "empty_state_marker_missing",
                missing_fields: Vec::new(),
            };
        }
        if schema.empty_state_selector.is_some() && !raw.empty_state_found {
            return ExtractionOutcome::SchemaDrift {
                reason: "empty_state_marker_missing",
                missing_fields: Vec::new(),
            };
        }
        return ExtractionOutcome::Empty;
    }

    let mut sanitized_items = Vec::with_capacity(raw.items.len());
    for item in raw.items.into_iter().take(schema.max_items) {
        let mut missing = Vec::new();
        let mut out = BTreeMap::new();
        for spec in selected_fields {
            match item.get(&spec.name).and_then(|v| v.as_deref()) {
                Some(val) if !val.trim().is_empty() => {
                    let Some(clean) = sanitize_public_field_text(val, spec.max_len) else {
                        return ExtractionOutcome::SchemaDrift {
                            reason: "field_sanitization_failed",
                            missing_fields: vec![spec.name.clone()],
                        };
                    };
                    out.insert(spec.name.clone(), clean);
                }
                _ => {
                    if spec.required {
                        missing.push(spec.name.clone());
                    }
                }
            }
        }
        if !missing.is_empty() {
            return ExtractionOutcome::SchemaDrift {
                reason: "required_field_missing",
                missing_fields: missing,
            };
        }
        if !out.is_empty() {
            sanitized_items.push(out);
        }
    }

    if sanitized_items.is_empty() {
        return ExtractionOutcome::SchemaDrift {
            reason: "all_fields_missing",
            missing_fields: Vec::new(),
        };
    }
    ExtractionOutcome::Ok(sanitized_items)
}
