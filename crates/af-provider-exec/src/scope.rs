use std::collections::BTreeMap;

use crate::error::{ExecError, ExecResult};
use crate::json::JsonValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderTier {
    Scoped,
    Unscoped,
    External,
}

impl ProviderTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scoped => "scoped",
            Self::Unscoped => "unscoped",
            Self::External => "external",
        }
    }
}

pub fn tier_for_provider(provider: &str) -> Option<ProviderTier> {
    let trimmed = provider.trim();
    if trimmed.eq_ignore_ascii_case("claude") || trimmed.eq_ignore_ascii_case("codex") {
        Some(ProviderTier::Scoped)
    } else if trimmed.eq_ignore_ascii_case("gemini")
        || trimmed.eq_ignore_ascii_case("cursor")
        || trimmed.eq_ignore_ascii_case("grok")
        || trimmed.eq_ignore_ascii_case("opencode")
        || trimmed.eq_ignore_ascii_case("generic-acp")
    {
        Some(ProviderTier::Unscoped)
    } else if trimmed.eq_ignore_ascii_case("agy") {
        Some(ProviderTier::External)
    } else {
        None
    }
}

pub fn check_scope(provider: &str, scoped: bool) -> ExecResult<JsonValue> {
    let tier = tier_for_provider(provider).ok_or_else(|| {
        ExecError::new(
            "unknown_provider",
            format!("unknown provider '{provider}'"),
            2,
        )
        .with_detail("provider", JsonValue::string(provider))
    })?;

    if tier == ProviderTier::External {
        return Err(ExecError::new(
            "unsupported",
            format!("provider '{provider}' is external-only and cannot be spawned"),
            2,
        )
        .with_detail("provider", JsonValue::string(provider))
        .with_detail("tier", JsonValue::string(tier.as_str()))
        .with_detail("scoped", JsonValue::Bool(scoped)));
    }

    if scoped && tier != ProviderTier::Scoped {
        return Err(ExecError::new(
            "unsupported",
            format!(
                "provider '{provider}' (tier '{}') does not support scoped af execution",
                tier.as_str()
            ),
            2,
        )
        .with_detail("provider", JsonValue::string(provider))
        .with_detail("tier", JsonValue::string(tier.as_str()))
        .with_detail("scoped", JsonValue::Bool(true)));
    }

    let mut receipt = BTreeMap::new();
    receipt.insert("ok".to_string(), JsonValue::Bool(true));
    receipt.insert("allowed".to_string(), JsonValue::Bool(true));
    receipt.insert("provider".to_string(), JsonValue::string(provider));
    receipt.insert("tier".to_string(), JsonValue::string(tier.as_str()));
    receipt.insert("scoped".to_string(), JsonValue::Bool(scoped));
    Ok(JsonValue::Object(receipt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_scoped_and_unscoped_for_tier1_providers() {
        for provider in ["claude", "codex"] {
            assert!(check_scope(provider, true).is_ok());
            assert!(check_scope(provider, false).is_ok());
        }
    }

    #[test]
    fn rejects_scoped_for_tier2_unscoped_providers() {
        for provider in ["gemini", "cursor", "grok", "opencode", "generic-acp"] {
            assert!(check_scope(provider, false).is_ok());
            let err = check_scope(provider, true).expect_err("scoped must fail");
            assert_eq!(err.code, "unsupported");
            assert_eq!(err.exit_code, 2);
        }
    }

    #[test]
    fn rejects_external_agy_in_all_modes() {
        let unscoped_err = check_scope("agy", false).expect_err("agy must be unsupported");
        assert_eq!(unscoped_err.code, "unsupported");
        let scoped_err = check_scope("agy", true).expect_err("agy scoped must be unsupported");
        assert_eq!(scoped_err.code, "unsupported");
    }

    #[test]
    fn rejects_unknown_provider() {
        let err = check_scope("nonexistent", false).expect_err("unknown must fail");
        assert_eq!(err.code, "unknown_provider");
    }
}
