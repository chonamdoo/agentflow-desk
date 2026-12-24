pub mod claude {
    use crate::providers::PmSwarmMcpAttachment;
    use crate::providers::claude::append_claude_mcp_attachment;

    /// Appends the `afdesk_pm` MCP config and allowed tools to Claude provider args when an attachment is present.
    pub fn append_pm_swarm_mcp_args(args: &mut Vec<String>, pm: Option<&PmSwarmMcpAttachment>) {
        if let Some(pm) = pm
            && let Some(config_path) = &pm.mcp_config_path
        {
            append_claude_mcp_attachment(
                args,
                config_path,
                &pm.server_name,
                &pm.allowed_tool_names,
            );
        }
    }
}

pub mod codex {
    use std::collections::BTreeMap;

    use crate::providers::PmSwarmMcpAttachment;
    pub use crate::providers::codex::append_codex_mcp_server_args;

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
}
