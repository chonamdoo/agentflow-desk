//! Pre-flight model tool limit enforcement and tool search index with `select:` and `+required` syntax.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::mcp::McpDegradedReport;

/// Maximum number of tool declarations permitted per model request before pre-flight deferral is required.
pub const MODEL_TOOL_LIMIT: usize = 128;

/// Result of checking a tool list against [`MODEL_TOOL_LIMIT`] (or a custom cap).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolLimitCheck {
    pub total_tools: usize,
    pub limit: usize,
    pub exceeded: bool,
    pub excess_count: usize,
    #[serde(default)]
    pub overflow_tools: Vec<String>,
}

/// Checks whether `tool_names` exceeds [`MODEL_TOOL_LIMIT`] (128).
pub fn check_model_tool_limit<S: AsRef<str>>(tool_names: &[S]) -> ToolLimitCheck {
    check_tool_limit_with(tool_names, MODEL_TOOL_LIMIT)
}

/// Checks whether `tool_names` exceeds an explicit `limit`.
pub fn check_tool_limit_with<S: AsRef<str>>(tool_names: &[S], limit: usize) -> ToolLimitCheck {
    let total_tools = tool_names.len();
    let exceeded = total_tools > limit;
    let excess_count = total_tools.saturating_sub(limit);
    let overflow_tools = if exceeded {
        tool_names[limit..]
            .iter()
            .map(|name| name.as_ref().to_string())
            .collect()
    } else {
        Vec::new()
    };

    ToolLimitCheck {
        total_tools,
        limit,
        exceeded,
        excess_count,
        overflow_tools,
    }
}

/// Searchable tool metadata indexed by [`ToolSearchIndex`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSearchEntry {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub server_name: Option<String>,
    #[serde(default)]
    pub required_params: Vec<String>,
}

/// Single ranked tool hit returned by [`ToolSearchIndex::search`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSearchMatch {
    pub name: String,
    pub score: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub server_name: Option<String>,
    #[serde(default)]
    pub selected: bool,
}

/// Structured output returned by [`ToolSearchIndex::search`], including MCP readiness metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSearchOutput {
    pub query: String,
    #[serde(default)]
    pub matches: Vec<ToolSearchMatch>,
    pub total_indexed: usize,
    pub exceeds_model_tool_limit: bool,
    #[serde(default)]
    pub pending_mcp_servers: Vec<String>,
    pub mcp_degraded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub degraded_report: Option<McpDegradedReport>,
}

/// In-memory tool index supporting `select:<name>`, `+required` filters, and keyword scoring.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolSearchIndex {
    entries: Vec<ToolSearchEntry>,
    pending_mcp_servers: Vec<String>,
    mcp_degraded: bool,
    degraded_report: Option<McpDegradedReport>,
}

impl ToolSearchIndex {
    /// Creates a new tool index from the provided entries.
    pub fn new(entries: Vec<ToolSearchEntry>) -> Self {
        Self {
            entries,
            pending_mcp_servers: Vec::new(),
            mcp_degraded: false,
            degraded_report: None,
        }
    }

    /// Attaches MCP pending servers and optional degraded startup report to search outputs.
    pub fn with_mcp_status(
        mut self,
        pending_mcp_servers: Vec<String>,
        degraded_report: Option<McpDegradedReport>,
    ) -> Self {
        let report_degraded = degraded_report
            .as_ref()
            .is_some_and(McpDegradedReport::is_degraded);
        self.mcp_degraded = !pending_mcp_servers.is_empty() || report_degraded;
        self.pending_mcp_servers = pending_mcp_servers;
        self.degraded_report = degraded_report;
        self
    }

    /// Explicitly sets the `mcp_degraded` flag reported in [`ToolSearchOutput`].
    pub fn set_mcp_degraded(&mut self, degraded: bool) {
        self.mcp_degraded = degraded;
    }

    /// Runs a pre-flight [`MODEL_TOOL_LIMIT`] check across all indexed tool names.
    pub fn preflight_limit_check(&self) -> ToolLimitCheck {
        let names: Vec<&str> = self.entries.iter().map(|e| e.name.as_str()).collect();
        check_model_tool_limit(&names)
    }

    /// Searches indexed tools using `select:<name>`, `+required` tokens, and keyword scoring.
    pub fn search(&self, query: &str, max_results: usize) -> ToolSearchOutput {
        let total_indexed = self.entries.len();
        let exceeds_model_tool_limit = total_indexed > MODEL_TOOL_LIMIT;
        let base_output = ToolSearchOutput {
            query: query.to_string(),
            matches: Vec::new(),
            total_indexed,
            exceeds_model_tool_limit,
            pending_mcp_servers: self.pending_mcp_servers.clone(),
            mcp_degraded: self.mcp_degraded,
            degraded_report: self.degraded_report.clone(),
        };

        if max_results == 0 || query.trim().is_empty() {
            return base_output;
        }

        let parsed = ParsedSearchQuery::parse(query);
        if parsed.select_names.is_empty()
            && parsed.required_tokens.is_empty()
            && parsed.keyword_tokens.is_empty()
        {
            return base_output;
        }

        let mut selected_set = BTreeSet::new();
        let mut ranked: Vec<ToolSearchMatch> = Vec::new();

        for target in &parsed.select_names {
            if let Some(entry) = self.find_selected_entry(target)
                && matches_all_required(entry, &parsed.required_tokens)
                && selected_set.insert(entry.name.clone())
            {
                ranked.push(ToolSearchMatch {
                    name: entry.name.clone(),
                    score: 10_000,
                    description: entry.description.clone(),
                    server_name: entry.server_name.clone(),
                    selected: true,
                });
            }
        }

        if !parsed.required_tokens.is_empty() || !parsed.keyword_tokens.is_empty() {
            let mut scored_rest: Vec<ToolSearchMatch> = Vec::new();
            for entry in &self.entries {
                if selected_set.contains(&entry.name) {
                    continue;
                }
                if !matches_all_required(entry, &parsed.required_tokens) {
                    continue;
                }
                let score = score_entry(entry, &parsed.required_tokens, &parsed.keyword_tokens);
                if score > 0 {
                    scored_rest.push(ToolSearchMatch {
                        name: entry.name.clone(),
                        score,
                        description: entry.description.clone(),
                        server_name: entry.server_name.clone(),
                        selected: false,
                    });
                }
            }
            scored_rest.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
            ranked.extend(scored_rest);
        }

        ranked.truncate(max_results);

        ToolSearchOutput {
            matches: ranked,
            ..base_output
        }
    }

    fn find_selected_entry(&self, target: &str) -> Option<&ToolSearchEntry> {
        if let Some(exact) = self.entries.iter().find(|entry| entry.name == target) {
            return Some(exact);
        }
        let target_lower = target.to_ascii_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.name.to_ascii_lowercase() == target_lower)
    }
}

struct ParsedSearchQuery {
    select_names: Vec<String>,
    required_tokens: Vec<String>,
    keyword_tokens: Vec<String>,
}

impl ParsedSearchQuery {
    fn parse(query: &str) -> Self {
        let mut select_names = Vec::new();
        let mut required_tokens = Vec::new();
        let mut keyword_tokens = Vec::new();

        for raw_token in query.split_whitespace() {
            if let Some(rest) = raw_token.strip_prefix("select:") {
                for name in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    select_names.push(name.to_string());
                }
                continue;
            }
            if let Some(req) = raw_token.strip_prefix('+') {
                let lowered = req.trim().to_ascii_lowercase();
                if !lowered.is_empty() {
                    required_tokens.push(lowered);
                }
                continue;
            }
            for part in split_keyword_parts(raw_token) {
                keyword_tokens.push(part);
            }
        }

        Self {
            select_names,
            required_tokens,
            keyword_tokens,
        }
    }
}

fn split_keyword_parts(token: &str) -> Vec<String> {
    token
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn entry_searchable_fields(entry: &ToolSearchEntry) -> (String, Vec<String>, String, String) {
    let name_lower = entry.name.to_ascii_lowercase();
    let name_parts = split_keyword_parts(&name_lower);
    let server_lower = entry
        .server_name
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let desc_lower = entry.description.to_ascii_lowercase();
    (name_lower, name_parts, server_lower, desc_lower)
}

fn matches_all_required(entry: &ToolSearchEntry, required_tokens: &[String]) -> bool {
    if required_tokens.is_empty() {
        return true;
    }
    let (name_lower, _name_parts, server_lower, desc_lower) = entry_searchable_fields(entry);
    required_tokens.iter().all(|req| {
        name_lower.contains(req)
            || server_lower.contains(req)
            || desc_lower.contains(req)
            || entry
                .keywords
                .iter()
                .any(|kw| kw.to_ascii_lowercase().contains(req))
            || entry
                .required_params
                .iter()
                .any(|param| param.to_ascii_lowercase().contains(req))
    })
}

fn score_entry(
    entry: &ToolSearchEntry,
    required_tokens: &[String],
    keyword_tokens: &[String],
) -> u32 {
    let (name_lower, name_parts, server_lower, desc_lower) = entry_searchable_fields(entry);
    let mut score: u32 = 0;

    for req in required_tokens {
        score = score.saturating_add(score_token(
            &name_lower,
            &name_parts,
            &server_lower,
            &desc_lower,
            entry,
            req,
        ));
    }

    if keyword_tokens.is_empty() {
        return score;
    }

    let joined_query = keyword_tokens.join("_");
    if name_lower == joined_query {
        score = score.saturating_add(100);
    }

    for kw in keyword_tokens {
        score = score.saturating_add(score_token(
            &name_lower,
            &name_parts,
            &server_lower,
            &desc_lower,
            entry,
            kw,
        ));
    }

    score
}

fn score_token(
    name_lower: &str,
    name_parts: &[String],
    server_lower: &str,
    desc_lower: &str,
    entry: &ToolSearchEntry,
    token: &str,
) -> u32 {
    let mut token_score: u32 = 0;
    if name_lower == token {
        token_score = token_score.saturating_add(100);
    } else if name_parts.iter().any(|part| part == token) {
        token_score = token_score.saturating_add(40);
    } else if name_parts.iter().any(|part| part.starts_with(token)) {
        token_score = token_score.saturating_add(25);
    } else if name_lower.contains(token) {
        token_score = token_score.saturating_add(20);
    }

    if !server_lower.is_empty() && server_lower == token {
        token_score = token_score.saturating_add(25);
    } else if !server_lower.is_empty() && server_lower.contains(token) {
        token_score = token_score.saturating_add(12);
    }

    if entry
        .keywords
        .iter()
        .any(|kw| kw.eq_ignore_ascii_case(token))
    {
        token_score = token_score.saturating_add(20);
    } else if entry
        .keywords
        .iter()
        .any(|kw| kw.to_ascii_lowercase().contains(token))
    {
        token_score = token_score.saturating_add(10);
    }

    if desc_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == token)
    {
        token_score = token_score.saturating_add(8);
    } else if desc_lower.contains(token) {
        token_score = token_score.saturating_add(4);
    }

    token_score
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{McpErrorSurface, McpFailedServer, McpLifecyclePhase};

    fn entry(name: &str, server: Option<&str>, desc: &str, keywords: &[&str]) -> ToolSearchEntry {
        ToolSearchEntry {
            name: name.to_string(),
            description: desc.to_string(),
            keywords: keywords.iter().map(|s| (*s).to_string()).collect(),
            server_name: server.map(str::to_string),
            required_params: Vec::new(),
        }
    }

    #[test]
    fn model_tool_limit_preflight_checks_exact_128_boundary() {
        assert_eq!(MODEL_TOOL_LIMIT, 128);

        let exact_128: Vec<String> = (0..128).map(|i| format!("tool_{i}")).collect();
        let ok = check_model_tool_limit(&exact_128);
        assert!(!ok.exceeded);
        assert_eq!(ok.total_tools, 128);
        assert_eq!(ok.excess_count, 0);
        assert!(ok.overflow_tools.is_empty());

        let over_129: Vec<String> = (0..129).map(|i| format!("tool_{i}")).collect();
        let bad = check_model_tool_limit(&over_129);
        assert!(bad.exceeded);
        assert_eq!(bad.total_tools, 129);
        assert_eq!(bad.excess_count, 1);
        assert_eq!(bad.overflow_tools, vec!["tool_128"]);
    }

    #[test]
    fn tool_search_supports_select_required_tokens_and_scoring() {
        let index = ToolSearchIndex::new(vec![
            entry(
                "mcp__github__create_issue",
                Some("github"),
                "Create a new issue in a GitHub repository",
                &["bug", "tracker"],
            ),
            entry(
                "mcp__github__list_issues",
                Some("github"),
                "List issues in a GitHub repository",
                &["query"],
            ),
            entry(
                "mcp__slack__post_message",
                Some("slack"),
                "Post a message or issue summary to a Slack channel",
                &["chat"],
            ),
            entry(
                "issue_helper",
                None,
                "Local utility for formatting issue links",
                &[],
            ),
        ]);

        let selected = index.search(
            "select:mcp__slack__post_message,mcp__github__create_issue",
            5,
        );
        assert_eq!(selected.matches.len(), 2);
        assert_eq!(selected.matches[0].name, "mcp__slack__post_message");
        assert!(selected.matches[0].selected);
        assert_eq!(selected.matches[1].name, "mcp__github__create_issue");
        assert!(selected.matches[1].selected);

        let required_only = index.search("+github +create", 10);
        assert_eq!(required_only.matches.len(), 1);
        assert_eq!(required_only.matches[0].name, "mcp__github__create_issue");

        let keyword_ranked = index.search("issue", 10);
        assert_eq!(keyword_ranked.matches.len(), 4);
        assert_eq!(keyword_ranked.matches[0].name, "issue_helper");
        assert_eq!(keyword_ranked.matches[1].name, "mcp__github__create_issue");
    }

    #[test]
    fn tool_search_propagates_pending_and_degraded_mcp_metadata() {
        let degraded = McpDegradedReport {
            total_configured: 2,
            ready_servers: vec!["github".to_string()],
            pending_servers: vec!["linear".to_string()],
            failed_servers: vec![McpFailedServer {
                server_name: "jira".to_string(),
                normalized_name: "jira".to_string(),
                signature: "scope=user|name=jira".to_string(),
                phase: McpLifecyclePhase::Connect,
                error: McpErrorSurface::new(
                    McpLifecyclePhase::Connect,
                    "timeout",
                    "connect timed out",
                    true,
                ),
            }],
            config_hash: "abc".to_string(),
        };

        let index = ToolSearchIndex::new(vec![entry(
            "mcp__github__get_pr",
            Some("github"),
            "Fetch pull request details",
            &["pr"],
        )])
        .with_mcp_status(vec!["linear".to_string()], Some(degraded));

        let output = index.search("pull request", 5);
        assert_eq!(output.matches.len(), 1);
        assert_eq!(output.pending_mcp_servers, vec!["linear"]);
        assert!(output.mcp_degraded);
        assert!(output.degraded_report.is_some());
        assert!(!output.exceeds_model_tool_limit);
    }
}
