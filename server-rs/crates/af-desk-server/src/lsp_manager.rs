pub use af_lsp_manager::*;

pub mod bridge {
    use std::path::Path;
    use std::sync::Arc;

    use serde_json::Value;

    use crate::providers::{IsolationScope, ResolvedPermission, SupportedProvider};

    pub use af_lsp_manager::bridge::*;

    pub struct SessionLspBridgeInput<'a> {
        pub manager: &'a Arc<super::LspManager>,
        pub data_dir: &'a Path,
        pub settings: Option<&'a Value>,
        pub session_id: &'a str,
        pub project_id: Option<&'a str>,
        pub worktree_root: &'a Path,
        pub provider: SupportedProvider,
        pub isolation: IsolationScope,
        pub permission: ResolvedPermission,
    }

    pub async fn maybe_prepare_session_lsp_bridge_mcp(
        input: SessionLspBridgeInput<'_>,
    ) -> Option<ActiveLspBridgeMcp> {
        maybe_prepare_lsp_bridge_mcp(LspBridgeTurnInput {
            manager: input.manager,
            data_dir: input.data_dir,
            settings: input.settings,
            session_id: input.session_id,
            project_id: input.project_id,
            worktree_root: input.worktree_root,
            permission_allows_bridge: matches!(input.isolation, IsolationScope::Session)
                && input.permission.allows_lsp_bridge(input.isolation),
            write_mcp_config_file: match input.provider {
                SupportedProvider::Claude => true,
                SupportedProvider::Codex | SupportedProvider::Agy => false,
            },
        })
        .await
    }
}

#[cfg(test)]
#[path = "lsp_manager/route_auth/tests.rs"]
mod tests;
