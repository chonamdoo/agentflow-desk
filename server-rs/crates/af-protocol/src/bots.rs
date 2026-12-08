use serde::{Deserialize, Serialize};

use crate::capabilities::CapabilityId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BotWriteScopeReason {
    AsConfigured,
    RepoTree,
    WorkspaceUnverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(
    tag = "mode",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum BotDirectWriteScope {
    ReadOnly {
        reason: BotWriteScopeReason,
    },
    WorkspaceWrite,
    Unavailable {
        reason: BotWriteScopeReason,
        blocked_by: String,
    },
}

impl BotDirectWriteScope {
    pub fn unavailable(reason: BotWriteScopeReason, blocked_by: CapabilityId) -> Self {
        Self::Unavailable {
            reason,
            blocked_by: blocked_by.id().to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BotEffectiveWriteScope {
    pub direct: BotDirectWriteScope,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn roundtrip(scope: BotDirectWriteScope, wire: serde_json::Value) {
        let effective = BotEffectiveWriteScope { direct: scope };
        let value = serde_json::to_value(&effective).expect("serialize scope");
        assert_eq!(value, json!({ "direct": wire }));
        let parsed: BotEffectiveWriteScope = serde_json::from_value(value).expect("parse scope");
        assert_eq!(parsed, effective);
    }

    #[test]
    fn each_scope_variant_has_a_mode_tagged_wire_shape() {
        roundtrip(
            BotDirectWriteScope::ReadOnly {
                reason: BotWriteScopeReason::AsConfigured,
            },
            json!({ "mode": "read_only", "reason": "as_configured" }),
        );
        roundtrip(
            BotDirectWriteScope::ReadOnly {
                reason: BotWriteScopeReason::RepoTree,
            },
            json!({ "mode": "read_only", "reason": "repo_tree" }),
        );
        roundtrip(
            BotDirectWriteScope::ReadOnly {
                reason: BotWriteScopeReason::WorkspaceUnverified,
            },
            json!({ "mode": "read_only", "reason": "workspace_unverified" }),
        );
        roundtrip(
            BotDirectWriteScope::WorkspaceWrite,
            json!({ "mode": "workspace_write" }),
        );
        roundtrip(
            BotDirectWriteScope::unavailable(
                BotWriteScopeReason::RepoTree,
                CapabilityId::ProvidersAgyReadOnly,
            ),
            json!({
                "mode": "unavailable",
                "reason": "repo_tree",
                "blockedBy": "providers.agy_read_only"
            }),
        );
    }

    #[test]
    fn unavailable_scope_requires_the_blocking_capability() {
        let missing = json!({ "direct": { "mode": "unavailable", "reason": "as_configured" } });
        assert!(serde_json::from_value::<BotEffectiveWriteScope>(missing).is_err());
        let snake = json!({
            "direct": {
                "mode": "unavailable",
                "reason": "as_configured",
                "blocked_by": "providers.agy_read_only"
            }
        });
        assert!(serde_json::from_value::<BotEffectiveWriteScope>(snake).is_err());
    }

    #[test]
    fn read_only_scope_requires_a_reason() {
        let missing = json!({ "direct": { "mode": "read_only" } });
        assert!(serde_json::from_value::<BotEffectiveWriteScope>(missing).is_err());
    }
}
