use std::collections::BTreeMap;

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonValue};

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
    } else if trimmed.eq_ignore_ascii_case("agy")
        || trimmed.eq_ignore_ascii_case("cursor")
        || trimmed.eq_ignore_ascii_case("grok")
        || trimmed.eq_ignore_ascii_case("opencode")
        || trimmed.eq_ignore_ascii_case("generic-acp")
    {
        Some(ProviderTier::Unscoped)
    } else {
        None
    }
}

fn validate_scope(provider: &str, scoped: bool) -> ExecResult<ProviderTier> {
    let tier = tier_for_provider(provider).ok_or_else(|| {
        ExecError::new(
            "unknown_provider",
            error::concat_parts(&["unknown provider '", provider, "'"]),
            2,
        )
        .with_detail("provider", JsonValue::string(provider))
    })?;

    if tier == ProviderTier::External {
        return Err(ExecError::new(
            "unsupported",
            error::concat_parts(&[
                "provider '",
                provider,
                "' is external-only and cannot be spawned",
            ]),
            2,
        )
        .with_detail("provider", JsonValue::string(provider))
        .with_detail("tier", JsonValue::string(tier.as_str()))
        .with_detail("scoped", JsonValue::Bool(scoped)));
    }

    if scoped && tier != ProviderTier::Scoped {
        return Err(ExecError::new(
            "unsupported",
            error::concat_parts(&[
                "provider '",
                provider,
                "' (tier '",
                tier.as_str(),
                "') does not support scoped af execution",
            ]),
            2,
        )
        .with_detail("provider", JsonValue::string(provider))
        .with_detail("tier", JsonValue::string(tier.as_str()))
        .with_detail("scoped", JsonValue::Bool(true)));
    }

    Ok(tier)
}

pub fn check_scope_write_json(provider: &str, scoped: bool, out: &mut String) -> ExecResult<()> {
    let tier = validate_scope(provider, scoped)?;
    out.push_str(r#"{"allowed":true,"ok":true,"provider":"#);
    json::write_escaped_string(provider, out);
    out.push_str(r#","scoped":"#);
    out.push_str(if scoped { "true" } else { "false" });
    out.push_str(r#","tier":""#);
    out.push_str(tier.as_str());
    out.push_str(r#""}"#);
    Ok(())
}

pub fn check_scope(provider: &str, scoped: bool) -> ExecResult<JsonValue> {
    let tier = validate_scope(provider, scoped)?;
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
        for provider in ["agy", "cursor", "grok", "opencode", "generic-acp"] {
            assert!(check_scope(provider, false).is_ok());
            let err = check_scope(provider, true).expect_err("scoped must fail");
            assert_eq!(err.code, "unsupported");
            assert_eq!(err.exit_code, 2);
        }
    }

    #[test]
    fn rejects_retired_gemini_and_unknown_provider() {
        for provider in ["gemini", "nonexistent"] {
            let err = check_scope(provider, false).expect_err("unknown must fail");
            assert_eq!(err.code, "unknown_provider");
        }
    }
}
