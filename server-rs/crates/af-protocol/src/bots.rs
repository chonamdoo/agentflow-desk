use serde::{Deserialize, Serialize};

use crate::capabilities::CapabilityId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BotWriteMode {
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BotWriteScopeMode {
    ReadOnly,
    WorkspaceWrite,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BotWriteScopeReason {
    AsConfigured,
    RepoTree,
    WorkspaceUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BotDirectWriteScope {
    pub mode: BotWriteScopeMode,
    pub reason: BotWriteScopeReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub blocked_by: Option<CapabilityId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BotEffectiveWriteScope {
    pub direct: BotDirectWriteScope,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_mode_values_use_snake_case_wire_names() {
        for (mode, wire) in [
            (BotWriteMode::ReadOnly, "read_only"),
            (BotWriteMode::WorkspaceWrite, "workspace_write"),
        ] {
            let json = serde_json::to_string(&mode).expect("serialize write mode");
            assert_eq!(json, format!("\"{wire}\""));
            let parsed: BotWriteMode = serde_json::from_str(&json).expect("parse write mode");
            assert_eq!(parsed, mode);
        }
        for (mode, wire) in [
            (BotWriteScopeMode::ReadOnly, "read_only"),
            (BotWriteScopeMode::WorkspaceWrite, "workspace_write"),
            (BotWriteScopeMode::Unavailable, "unavailable"),
        ] {
            let json = serde_json::to_string(&mode).expect("serialize scope mode");
            assert_eq!(json, format!("\"{wire}\""));
            let parsed: BotWriteScopeMode = serde_json::from_str(&json).expect("parse scope mode");
            assert_eq!(parsed, mode);
        }
        for (reason, wire) in [
            (BotWriteScopeReason::AsConfigured, "as_configured"),
            (BotWriteScopeReason::RepoTree, "repo_tree"),
            (
                BotWriteScopeReason::WorkspaceUnverified,
                "workspace_unverified",
            ),
        ] {
            let json = serde_json::to_string(&reason).expect("serialize reason");
            assert_eq!(json, format!("\"{wire}\""));
            let parsed: BotWriteScopeReason = serde_json::from_str(&json).expect("parse reason");
            assert_eq!(parsed, reason);
        }
    }

    #[test]
    fn effective_write_scope_wire_shape_omits_absent_blocker() {
        let scope = BotEffectiveWriteScope {
            direct: BotDirectWriteScope {
                mode: BotWriteScopeMode::ReadOnly,
                reason: BotWriteScopeReason::RepoTree,
                blocked_by: None,
            },
        };
        let value = serde_json::to_value(scope).expect("serialize scope");
        assert_eq!(
            value,
            serde_json::json!({ "direct": { "mode": "read_only", "reason": "repo_tree" } })
        );
        let parsed: BotEffectiveWriteScope = serde_json::from_value(value).expect("parse scope");
        assert_eq!(parsed, scope);
    }

    #[test]
    fn unavailable_scope_names_the_blocking_capability() {
        let scope = BotEffectiveWriteScope {
            direct: BotDirectWriteScope {
                mode: BotWriteScopeMode::Unavailable,
                reason: BotWriteScopeReason::AsConfigured,
                blocked_by: Some(CapabilityId::ProvidersAgyReadOnly),
            },
        };
        let value = serde_json::to_value(scope).expect("serialize scope");
        assert_eq!(
            value,
            serde_json::json!({
                "direct": {
                    "mode": "unavailable",
                    "reason": "as_configured",
                    "blockedBy": "providers.agy_read_only"
                }
            })
        );
        let parsed: BotEffectiveWriteScope = serde_json::from_value(value).expect("parse scope");
        assert_eq!(parsed, scope);
    }
}
