#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
use crate::providers::PmSwarmMcpAttachment;

pub use crate::pm_swarm_argv::codex::{PM_MCP_TOKEN_ENV_VAR, append_pm_swarm_mcp_args};

#[cfg(test)]
mod tests {
    use super::*;

    pub fn attachment() -> PmSwarmMcpAttachment {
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
