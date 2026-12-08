use std::collections::BTreeMap;

use crate::providers::PmSwarmMcpAttachment;
use crate::providers::codex::append_codex_mcp_server_args;

/// Bearer token environment variable consumed by the Codex `afdesk_pm` MCP server entry.
pub const PM_MCP_TOKEN_ENV_VAR: &str = "AFDESK_PM_MCP_TOKEN";

/// Appends the `afdesk_pm` MCP server entry and bearer env var to Codex provider args when an attachment is present.
pub fn append_pm_swarm_mcp_args(
    args: &mut Vec<String>,
    env: &mut BTreeMap<String, String>,
    pm: Option<&PmSwarmMcpAttachment>,
) {
    if let Some(pm) = pm {
        append_codex_mcp_server_args(
            args,
            env,
            &pm.server_name,
            &pm.url,
            PM_MCP_TOKEN_ENV_VAR,
            &pm.token,
            &pm.allowed_tool_names,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment() -> PmSwarmMcpAttachment {
        PmSwarmMcpAttachment {
            url: "http://127.0.0.1:1/mcp".to_string(),
            token: "tok".to_string(),
            server_name: "afdesk_pm".to_string(),
            allowed_tool_names: vec!["start_session".to_string()],
            mcp_config_path: None,
        }
    }

    #[test]
    fn appends_server_entry_with_bearer_env_var() {
        let mut args = Vec::new();
        let mut env = BTreeMap::new();
        append_pm_swarm_mcp_args(&mut args, &mut env, Some(&attachment()));
        let joined = args.join(" ");
        assert!(joined.contains("mcp_servers.afdesk_pm.url=\"http://127.0.0.1:1/mcp\""));
        assert!(
            joined.contains("mcp_servers.afdesk_pm.bearer_token_env_var=\"AFDESK_PM_MCP_TOKEN\"")
        );
        assert!(joined.contains("mcp_servers.afdesk_pm.enabled_tools=[\"start_session\"]"));
        assert_eq!(
            env.get(PM_MCP_TOKEN_ENV_VAR).map(String::as_str),
            Some("tok")
        );
        assert!(!joined.contains("tok\""));
    }

    #[test]
    fn appends_nothing_without_attachment() {
        let mut args = Vec::new();
        let mut env = BTreeMap::new();
        append_pm_swarm_mcp_args(&mut args, &mut env, None);
        assert!(args.is_empty());
        assert!(env.is_empty());
    }
}
