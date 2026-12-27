//! Secret-free MCP naming, scoped configuration hashing, and degraded lifecycle/discovery reporting.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::digest::sha256_hex;

const MAX_ERROR_MESSAGE_CHARS: usize = 512;
const REDACTED_MARKER: &str = "[REDACTED]";

const SECRET_KEY_MARKERS: [&str; 12] = [
    "token",
    "secret",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "authorization",
    "auth",
    "credential",
    "cookie",
    "private_key",
    "access_key",
];

const TOKEN_PREFIXES: [&str; 7] = [
    "sk-ant-", "sk-proj-", "sk-", "ghp_", "gho_", "xoxb-", "xoxp-",
];

/// Normalizes an MCP server or tool name to lowercase ASCII `[a-z0-9_-]` without consecutive underscores.
pub fn normalize_name_for_mcp(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' {
            out.push('-');
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// Returns the canonical `mcp__<normalized_server>__` tool prefix for an MCP server.
pub fn mcp_tool_prefix(server_name: &str) -> String {
    let normalized = normalize_name_for_mcp(server_name);
    let server = if normalized.is_empty() {
        "unnamed"
    } else {
        normalized.as_str()
    };
    format!("mcp__{server}__")
}

/// Returns the canonical `mcp__<normalized_server>__<normalized_tool>` qualified tool name.
pub fn mcp_tool_name(server_name: &str, tool_name: &str) -> String {
    let prefix = mcp_tool_prefix(server_name);
    let normalized_tool = normalize_name_for_mcp(tool_name);
    let tool = if normalized_tool.is_empty() {
        "tool"
    } else {
        normalized_tool.as_str()
    };
    let qualified = format!("{prefix}{tool}");
    if qualified.len() <= 64 {
        return qualified;
    }
    let digest = sha256_hex(qualified.as_bytes());
    let server = &prefix[5..prefix.len() - 2];
    let server = server[..server.len().min(24)].trim_end_matches('_');
    let tool_budget = 64 - "mcp____".len() - server.len() - 17;
    let tool = tool[..tool.len().min(tool_budget)].trim_end_matches('_');
    format!("mcp__{server}__{tool}_{}", &digest[..16])
}

/// Strips userinfo and query/fragment secrets from an MCP endpoint URL for safe display and hashing.
pub fn redact_mcp_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(mut parsed) = Url::parse(trimmed) else {
        return strip_inline_url_secrets(trimmed);
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.to_string()
}

/// Transport definition for an MCP server configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum McpTransportConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Http {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
    Sse {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

/// Scoped MCP server configuration entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    pub name: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub transport: McpTransportConfig,
}

fn default_enabled() -> bool {
    true
}

/// Returns a deterministic, secret-free signature describing an MCP server configuration.
pub fn mcp_server_signature(config: &McpServerConfig) -> String {
    let normalized_name = normalize_name_for_mcp(&config.name);
    let scope = config.scope.trim().to_ascii_lowercase();
    let state = if config.enabled {
        "enabled"
    } else {
        "disabled"
    };
    match &config.transport {
        McpTransportConfig::Stdio {
            command,
            args,
            cwd,
            env,
        } => {
            let safe_args: Vec<String> = args.iter().map(|a| sanitize_cli_arg(a)).collect();
            let env_keys: Vec<&str> = env.keys().map(String::as_str).collect();
            let cwd_label = cwd.as_deref().map(str::trim).unwrap_or("");
            format!(
                "scope={scope}|name={normalized_name}|state={state}|transport=stdio|cmd={}|args=[{}]|cwd={cwd_label}|env_keys=[{}]",
                command.trim(),
                safe_args.join(","),
                env_keys.join(","),
            )
        }
        McpTransportConfig::Http { url, headers } => {
            let safe_url = redact_mcp_url(url);
            let header_keys = sorted_lowercase_keys(headers);
            format!(
                "scope={scope}|name={normalized_name}|state={state}|transport=http|url={safe_url}|header_keys=[{}]",
                header_keys.join(","),
            )
        }
        McpTransportConfig::Sse { url, headers } => {
            let safe_url = redact_mcp_url(url);
            let header_keys = sorted_lowercase_keys(headers);
            format!(
                "scope={scope}|name={normalized_name}|state={state}|transport=sse|url={safe_url}|header_keys=[{}]",
                header_keys.join(","),
            )
        }
    }
}

/// Computes a deterministic, secret-free SHA-256 hex digest over a scoped MCP server list.
pub fn scoped_mcp_config_hash(scope: &str, servers: &[McpServerConfig]) -> String {
    let mut signatures: Vec<String> = servers.iter().map(mcp_server_signature).collect();
    signatures.sort();
    let normalized_scope = scope.trim().to_ascii_lowercase();
    let payload = format!("scope={normalized_scope}\n{}", signatures.join("\n"));
    sha256_hex(payload.as_bytes())
}

/// Lifecycle phase of an MCP server during startup, discovery, and teardown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpLifecyclePhase {
    Config,
    Connect,
    Initialize,
    Discovery,
    Ready,
    Degraded,
    Shutdown,
    Failed,
}

/// Sanitized, credential-free error surface captured for an MCP server failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpErrorSurface {
    pub phase: McpLifecyclePhase,
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
}

impl McpErrorSurface {
    /// Creates an [`McpErrorSurface`] after scrubbing credentials from `raw_message`.
    pub fn new(
        phase: McpLifecyclePhase,
        code: impl Into<String>,
        raw_message: &str,
        retryable: bool,
    ) -> Self {
        Self {
            phase,
            code: code.into(),
            message: sanitize_mcp_error_message(raw_message),
            retryable,
        }
    }
}

/// Scrubs bearer/basic tokens, URL credentials/queries, secret env pairs, and known API key prefixes.
pub fn sanitize_mcp_error_message(raw: &str) -> String {
    truncate_utf8(&redact_secrets_in_text(raw), MAX_ERROR_MESSAGE_CHARS)
}

pub(crate) fn redact_secrets_in_text(raw: &str) -> String {
    let mut redacted = redact_auth_schemes(raw.trim());
    redacted = redact_urls_in_text(&redacted);
    redacted = redact_key_value_secrets(&redacted);
    redact_token_prefixes(&redacted)
}

/// Record of a single MCP server that failed during partial-failure startup or discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpFailedServer {
    pub server_name: String,
    pub normalized_name: String,
    pub signature: String,
    pub phase: McpLifecyclePhase,
    pub error: McpErrorSurface,
}

impl McpFailedServer {
    /// Builds a sanitized failure record from a server configuration and raw failure details.
    pub fn from_config(
        config: &McpServerConfig,
        phase: McpLifecyclePhase,
        code: impl Into<String>,
        raw_message: &str,
        retryable: bool,
    ) -> Self {
        Self {
            server_name: config.name.clone(),
            normalized_name: normalize_name_for_mcp(&config.name),
            signature: mcp_server_signature(config),
            phase,
            error: McpErrorSurface::new(phase, code, raw_message, retryable),
        }
    }
}

/// Aggregated partial-failure degraded startup status for configured MCP servers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpDegradedReport {
    pub total_configured: usize,
    #[serde(default)]
    pub ready_servers: Vec<String>,
    #[serde(default)]
    pub pending_servers: Vec<String>,
    #[serde(default)]
    pub failed_servers: Vec<McpFailedServer>,
    #[serde(default)]
    pub config_hash: String,
}

impl McpDegradedReport {
    /// Returns true when any configured MCP server is failed or still pending.
    pub fn is_degraded(&self) -> bool {
        !self.failed_servers.is_empty() || !self.pending_servers.is_empty()
    }

    /// Returns true when configured MCP servers exist and none reached `Ready`.
    pub fn all_failed(&self) -> bool {
        self.total_configured > 0
            && self.ready_servers.is_empty()
            && !self.failed_servers.is_empty()
    }

    /// Returns a concise, secret-free diagnostic summary of startup health.
    pub fn summary(&self) -> String {
        let failed_names: Vec<&str> = self
            .failed_servers
            .iter()
            .map(|s| s.server_name.as_str())
            .collect();
        if failed_names.is_empty() && self.pending_servers.is_empty() {
            return format!(
                "{}/{} MCP servers ready",
                self.ready_servers.len(),
                self.total_configured
            );
        }
        format!(
            "{}/{} MCP servers ready ({} pending, {} failed: [{}])",
            self.ready_servers.len(),
            self.total_configured,
            self.pending_servers.len(),
            failed_names.len(),
            failed_names.join(", "),
        )
    }
}

/// Discovered MCP tool descriptor bound to its canonical `mcp__<server>__<tool>` name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpDiscoveredTool {
    pub server_name: String,
    pub raw_name: String,
    pub qualified_name: String,
    #[serde(default)]
    pub description: String,
}

/// Per-server outcome supplied to [`McpToolDiscoveryReport::from_outcomes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpServerDiscoveryOutcome {
    Ready {
        server_name: String,
        tools: Vec<(String, String)>,
    },
    Pending {
        server_name: String,
    },
    Failed {
        server: McpServerConfig,
        phase: McpLifecyclePhase,
        code: String,
        raw_message: String,
        retryable: bool,
    },
}

/// Combined tool discovery and partial-failure degraded startup report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolDiscoveryReport {
    #[serde(default)]
    pub discovered_tools: Vec<McpDiscoveredTool>,
    #[serde(default)]
    pub skipped_tools: Vec<String>,
    pub degraded: McpDegradedReport,
}

impl McpToolDiscoveryReport {
    /// Aggregates per-server outcomes into a deduplicated, secret-free discovery report.
    pub fn from_outcomes(
        scope: &str,
        configured_servers: &[McpServerConfig],
        outcomes: &[McpServerDiscoveryOutcome],
    ) -> Self {
        let mut ready_servers = Vec::new();
        let mut pending_servers = Vec::new();
        let mut failed_servers = Vec::new();
        let mut discovered_tools = Vec::new();
        let mut skipped_tools = Vec::new();
        let mut seen_qualified = BTreeSet::new();

        for outcome in outcomes {
            match outcome {
                McpServerDiscoveryOutcome::Ready { server_name, tools } => {
                    ready_servers.push(server_name.clone());
                    for (raw_name, description) in tools {
                        if normalize_name_for_mcp(raw_name).is_empty() {
                            skipped_tools.push(format!("{server_name}:{raw_name}"));
                            continue;
                        }
                        let qualified = mcp_tool_name(server_name, raw_name);
                        if !seen_qualified.insert(qualified.clone()) {
                            skipped_tools.push(qualified);
                            continue;
                        }
                        discovered_tools.push(McpDiscoveredTool {
                            server_name: server_name.clone(),
                            raw_name: raw_name.clone(),
                            qualified_name: qualified,
                            description: sanitize_mcp_error_message(description),
                        });
                    }
                }
                McpServerDiscoveryOutcome::Pending { server_name } => {
                    pending_servers.push(server_name.clone());
                }
                McpServerDiscoveryOutcome::Failed {
                    server,
                    phase,
                    code,
                    raw_message,
                    retryable,
                } => {
                    failed_servers.push(McpFailedServer::from_config(
                        server,
                        *phase,
                        code.clone(),
                        raw_message,
                        *retryable,
                    ));
                }
            }
        }

        Self {
            discovered_tools,
            skipped_tools,
            degraded: McpDegradedReport {
                total_configured: configured_servers.len(),
                ready_servers,
                pending_servers,
                failed_servers,
                config_hash: scoped_mcp_config_hash(scope, configured_servers),
            },
        }
    }
}

fn sorted_lowercase_keys(map: &BTreeMap<String, String>) -> Vec<String> {
    let mut keys: Vec<String> = map.keys().map(|k| k.trim().to_ascii_lowercase()).collect();
    keys.sort();
    keys.dedup();
    keys
}

fn sanitize_cli_arg(arg: &str) -> String {
    if let Some((k, _)) = arg.split_once('=')
        && is_secret_key(k)
    {
        return format!("{k}={REDACTED_MARKER}");
    }
    if arg.contains("://") {
        return redact_mcp_url(arg);
    }
    if TOKEN_PREFIXES.iter().any(|prefix| arg.starts_with(prefix)) {
        return REDACTED_MARKER.to_string();
    }
    arg.to_string()
}

fn is_secret_key(raw_key: &str) -> bool {
    let lowered = raw_key
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '-'))
        .to_ascii_lowercase();
    SECRET_KEY_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

fn strip_inline_url_secrets(raw: &str) -> String {
    let Some(scheme_end) = raw.find("://") else {
        return raw.to_string();
    };
    let after_scheme = &raw[scheme_end + 3..];
    let without_query = after_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let authority_end = without_query.find('/').unwrap_or(without_query.len());
    let authority = &without_query[..authority_end];
    let path = &without_query[authority_end..];
    let host_part = authority.rsplit('@').next().unwrap_or(authority);
    format!("{}://{}{}", &raw[..scheme_end], host_part, path)
}

fn redact_auth_schemes(input: &str) -> String {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut redact_next = false;
    for token in tokens {
        if redact_next {
            out.push(REDACTED_MARKER);
            redact_next = false;
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if lower == "bearer" || lower == "basic" {
            out.push(token);
            redact_next = true;
        } else {
            out.push(token);
        }
    }
    out.join(" ")
}

fn redact_urls_in_text(input: &str) -> String {
    let mut out = Vec::new();
    for token in input.split_whitespace() {
        if token.contains("://") {
            let trimmed =
                token.trim_matches(|c: char| matches!(c, ',' | ';' | ')' | ']' | '"' | '\''));
            out.push(redact_mcp_url(trimmed));
        } else {
            out.push(token.to_string());
        }
    }
    out.join(" ")
}

fn redact_key_value_secrets(input: &str) -> String {
    let mut out = Vec::new();
    for token in input.split_whitespace() {
        if let Some((key, _val)) = token.split_once('=')
            && is_secret_key(key)
        {
            out.push(format!("{key}={REDACTED_MARKER}"));
            continue;
        }
        if let Some((key, _val)) = token.split_once(':')
            && is_secret_key(key)
            && !token.contains("://")
        {
            out.push(format!("{key}:{REDACTED_MARKER}"));
            continue;
        }
        out.push(token.to_string());
    }
    out.join(" ")
}

fn redact_token_prefixes(input: &str) -> String {
    let mut out = Vec::new();
    for token in input.split_whitespace() {
        let bare = token.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | ']'));
        if TOKEN_PREFIXES.iter().any(|p| bare.starts_with(p)) && bare.len() > 6 {
            out.push(REDACTED_MARKER.to_string());
        } else {
            out.push(token.to_string());
        }
    }
    out.join(" ")
}

fn truncate_utf8(input: &str, max_chars: usize) -> String {
    if let Some((idx, _)) = input.char_indices().nth(max_chars) {
        return format!("{}...", &input[..idx]);
    }
    input.to_string()
}

/// Status of an MCP server in pre-send `/mcp` preview (`GET /api/mcp/preview`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpPreviewStatus {
    ConnectOnSend,
    Ready,
    Error,
    #[default]
    #[serde(other)]
    Unknown,
}

impl McpPreviewStatus {
    /// Returns the plain Korean label displayed on pre-send MCP preview pills.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::ConnectOnSend => "전송 시 연결",
            Self::Ready => "준비됨",
            Self::Error => "연결 오류",
            Self::Unknown => "확인 필요",
        }
    }
}

/// Single MCP server entry returned by `GET /api/mcp/preview`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPreviewServer {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub status: McpPreviewStatus,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Response returned by `GET /api/mcp/preview`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPreviewResponse {
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub servers: Vec<McpPreviewServer>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stdio_server(name: &str, secret_token: &str) -> McpServerConfig {
        let mut env = BTreeMap::new();
        env.insert("GITHUB_TOKEN".to_string(), secret_token.to_string());
        env.insert("LOG_LEVEL".to_string(), "info".to_string());
        McpServerConfig {
            name: name.to_string(),
            scope: "project".to_string(),
            enabled: true,
            transport: McpTransportConfig::Stdio {
                command: "npx".to_string(),
                args: vec![
                    "-y".to_string(),
                    "@modelcontextprotocol/server-github".to_string(),
                    format!("--token={secret_token}"),
                ],
                cwd: Some("/workspace".to_string()),
                env,
            },
        }
    }

    fn sample_http_server(name: &str, url: &str, auth_header: &str) -> McpServerConfig {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), auth_header.to_string());
        headers.insert("X-Workspace".to_string(), "core".to_string());
        McpServerConfig {
            name: name.to_string(),
            scope: "user".to_string(),
            enabled: true,
            transport: McpTransportConfig::Http {
                url: url.to_string(),
                headers,
            },
        }
    }

    #[test]
    fn normalize_and_tool_naming_handle_edge_cases() {
        assert_eq!(
            normalize_name_for_mcp("GitHub Enterprise"),
            "github_enterprise"
        );
        assert_eq!(
            normalize_name_for_mcp("  my.server/v2__beta "),
            "my_server_v2_beta"
        );
        assert_eq!(normalize_name_for_mcp("linear-mcp"), "linear-mcp");
        assert_eq!(normalize_name_for_mcp("..."), "");

        assert_eq!(mcp_tool_prefix("GitHub.MCP"), "mcp__github_mcp__");
        assert_eq!(mcp_tool_prefix("..."), "mcp__unnamed__");
        assert_eq!(
            mcp_tool_name("GitHub.MCP", "create.issue/v1"),
            "mcp__github_mcp__create_issue_v1"
        );
        assert_eq!(mcp_tool_name("github", "   "), "mcp__github__tool");
    }

    #[test]
    fn signatures_and_scoped_hash_are_secret_free_and_order_independent() {
        let canary = "ghp_CANARY_SUPER_SECRET_123456";
        let s1 = sample_stdio_server("GitHub", canary);
        let s2 = sample_http_server(
            "RemoteDocs",
            "https://alice:CANARY_PASS@mcp.example.com/v1/sse?api_key=CANARY_QUERY",
            "Bearer CANARY_BEARER_JWT",
        );

        let sig1 = mcp_server_signature(&s1);
        let sig2 = mcp_server_signature(&s2);
        assert!(!sig1.contains("CANARY"));
        assert!(!sig2.contains("CANARY"));
        assert!(!sig2.contains("alice"));
        assert!(sig1.contains("env_keys=[GITHUB_TOKEN,LOG_LEVEL]"));
        assert!(sig2.contains("url=https://mcp.example.com/v1/sse"));
        assert!(sig2.contains("header_keys=[authorization,x-workspace]"));

        let s1_rotated = sample_stdio_server("GitHub", "ghp_DIFFERENT_SECRET_999999");
        let hash_a = scoped_mcp_config_hash("Project", &[s1.clone(), s2.clone()]);
        let hash_b = scoped_mcp_config_hash("project", &[s2, s1_rotated]);
        assert_eq!(hash_a.len(), 64);
        assert_eq!(hash_a, hash_b);

        let hash_other_scope = scoped_mcp_config_hash("user", &[s1]);
        assert_ne!(hash_a, hash_other_scope);
    }

    #[test]
    fn error_surface_redacts_credentials_and_preserves_utf8() {
        let raw = "connect failed: Authorization: Bearer sk-ant-SECRET999 to https://bob:pw@api.example.com/mcp?token=abc OPENAI_API_KEY=sk-1234567890";
        let surface =
            McpErrorSurface::new(McpLifecyclePhase::Initialize, "auth_failed", raw, false);

        assert!(!surface.message.contains("SECRET999"));
        assert!(!surface.message.contains("bob"));
        assert!(!surface.message.contains("pw"));
        assert!(!surface.message.contains("token=abc"));
        assert!(!surface.message.contains("sk-1234567890"));
        assert!(surface.message.contains(REDACTED_MARKER));
        assert!(surface.message.contains("https://api.example.com/mcp"));

        let long_korean = "오류발생".repeat(200);
        let truncated = sanitize_mcp_error_message(&long_korean);
        assert!(truncated.ends_with("..."));
        assert!(truncated.chars().count() <= MAX_ERROR_MESSAGE_CHARS + 3);
    }

    #[test]
    fn degraded_startup_and_discovery_report_isolate_partial_failures() {
        let s_ok = sample_stdio_server("github", "ghp_SECRET_A");
        let s_pending = sample_stdio_server("slack", "xoxb-SECRET_B");
        let s_fail = sample_http_server(
            "jira",
            "https://user:SECRET_PW@jira.example.com/mcp?token=SECRET_Q",
            "Bearer SECRET_BEARER",
        );
        let configured = vec![s_ok, s_pending, s_fail.clone()];

        let outcomes = vec![
            McpServerDiscoveryOutcome::Ready {
                server_name: "github".to_string(),
                tools: vec![
                    ("create_issue".to_string(), "Create a GitHub issue".to_string()),
                    ("create.issue".to_string(), "Duplicate normalized name".to_string()),
                    ("...".to_string(), "Invalid empty tool".to_string()),
                ],
            },
            McpServerDiscoveryOutcome::Pending {
                server_name: "slack".to_string(),
            },
            McpServerDiscoveryOutcome::Failed {
                server: s_fail,
                phase: McpLifecyclePhase::Connect,
                code: "http_401".to_string(),
                raw_message: "401 Unauthorized Bearer SECRET_BEARER at https://user:SECRET_PW@jira.example.com/mcp?token=SECRET_Q".to_string(),
                retryable: false,
            },
        ];

        let report = McpToolDiscoveryReport::from_outcomes("project", &configured, &outcomes);
        assert_eq!(report.discovered_tools.len(), 1);
        assert_eq!(
            report.discovered_tools[0].qualified_name,
            "mcp__github__create_issue"
        );
        assert_eq!(report.skipped_tools.len(), 2);
        assert!(report.degraded.is_degraded());
        assert!(!report.degraded.all_failed());
        assert_eq!(report.degraded.ready_servers, vec!["github"]);
        assert_eq!(report.degraded.pending_servers, vec!["slack"]);
        assert_eq!(report.degraded.failed_servers.len(), 1);

        let serialized = serde_json::to_string(&report).expect("serialize");
        assert!(!serialized.contains("SECRET_A"));
        assert!(!serialized.contains("SECRET_B"));
        assert!(!serialized.contains("SECRET_PW"));
        assert!(!serialized.contains("SECRET_Q"));
        assert!(!serialized.contains("SECRET_BEARER"));
    }
}
