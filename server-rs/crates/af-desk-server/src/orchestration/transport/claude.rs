use crate::providers::PmSwarmMcpAttachment;
use crate::providers::claude::append_claude_mcp_attachment;

/// Appends the `afdesk_pm` MCP config and allowed tools to Claude provider args when an attachment is present.
pub fn append_pm_swarm_mcp_args(args: &mut Vec<String>, pm: Option<&PmSwarmMcpAttachment>) {
    if let Some(pm) = pm
        && let Some(config_path) = &pm.mcp_config_path
    {
        append_claude_mcp_attachment(args, config_path, &pm.server_name, &pm.allowed_tool_names);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn attachment(config: Option<&str>) -> PmSwarmMcpAttachment {
        PmSwarmMcpAttachment {
            url: "http://127.0.0.1:1/mcp".to_string(),
            token: "tok".to_string(),
            server_name: "afdesk_pm".to_string(),
            allowed_tool_names: vec!["start_session".to_string(), "plan_slices".to_string()],
            mcp_config_path: config.map(PathBuf::from),
        }
    }

    #[test]
    fn appends_config_and_only_afdesk_pm_tools() {
        let mut args = vec!["-p".to_string()];
        append_pm_swarm_mcp_args(&mut args, Some(&attachment(Some("/tmp/pm.json"))));
        let at = args.iter().position(|a| a == "--mcp-config").expect("flag");
        assert_eq!(args[at + 1], "/tmp/pm.json");
        let joined = args.join(" ");
        assert!(joined.contains("mcp__afdesk_pm__start_session"));
        assert!(joined.contains("mcp__afdesk_pm__plan_slices"));
    }

    #[test]
    fn appends_nothing_without_attachment_or_config() {
        let mut none = vec!["-p".to_string()];
        append_pm_swarm_mcp_args(&mut none, Some(&attachment(None)));
        append_pm_swarm_mcp_args(&mut none, None);
        assert_eq!(none, vec!["-p".to_string()]);
    }
}
