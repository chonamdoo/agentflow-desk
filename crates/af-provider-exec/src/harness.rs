use std::collections::BTreeMap;

use crate::error::{ExecError, ExecResult};
use crate::json::JsonValue;
use crate::scope::ProviderTier;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessEntry {
    pub harness: &'static str,
    pub provider_id: Option<&'static str>,
    pub tier: Option<ProviderTier>,
    pub spawnable: bool,
    pub kind: &'static str,
    pub aliases: &'static [&'static str],
}

const HARNESS_TABLE: &[HarnessEntry] = &[
    HarnessEntry {
        harness: "claude-code",
        provider_id: Some("claude"),
        tier: Some(ProviderTier::Scoped),
        spawnable: true,
        kind: "provider",
        aliases: &["claude-code", "claude_cli", "claude"],
    },
    HarnessEntry {
        harness: "codex",
        provider_id: Some("codex"),
        tier: Some(ProviderTier::Scoped),
        spawnable: true,
        kind: "provider",
        aliases: &["codex", "codex_cli"],
    },
    HarnessEntry {
        harness: "gemini",
        provider_id: Some("gemini"),
        tier: Some(ProviderTier::Unscoped),
        spawnable: true,
        kind: "provider",
        aliases: &["gemini", "gemini_cli"],
    },
    HarnessEntry {
        harness: "grok",
        provider_id: Some("grok"),
        tier: Some(ProviderTier::Unscoped),
        spawnable: true,
        kind: "provider",
        aliases: &["grok"],
    },
    HarnessEntry {
        harness: "cursor",
        provider_id: Some("cursor"),
        tier: Some(ProviderTier::Unscoped),
        spawnable: true,
        kind: "provider",
        aliases: &["cursor"],
    },
    HarnessEntry {
        harness: "opencode",
        provider_id: Some("opencode"),
        tier: Some(ProviderTier::Unscoped),
        spawnable: true,
        kind: "provider",
        aliases: &["opencode"],
    },
    HarnessEntry {
        harness: "agy",
        provider_id: Some("agy"),
        tier: Some(ProviderTier::External),
        spawnable: false,
        kind: "external",
        aliases: &["agy"],
    },
    HarnessEntry {
        harness: "acp",
        provider_id: Some("generic-acp"),
        tier: Some(ProviderTier::Unscoped),
        spawnable: true,
        kind: "provider",
        aliases: &["acp", "generic-acp"],
    },
    HarnessEntry {
        harness: "ollama",
        provider_id: None,
        tier: None,
        spawnable: false,
        kind: "local_endpoint",
        aliases: &["ollama"],
    },
    HarnessEntry {
        harness: "lmstudio",
        provider_id: None,
        tier: None,
        spawnable: false,
        kind: "local_endpoint",
        aliases: &["lmstudio"],
    },
];

pub fn resolve_harness(name: &str) -> ExecResult<HarnessEntry> {
    let normalized = name.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(ExecError::invalid_args("harness name must not be empty"));
    }

    for entry in HARNESS_TABLE {
        if entry.aliases.contains(&normalized.as_str()) {
            return Ok(*entry);
        }
    }

    Err(ExecError::new(
        "unknown_harness",
        format!("unknown harness or provider '{name}'"),
        2,
    )
    .with_detail("input", JsonValue::string(name)))
}

pub fn format_resolution(input: &str, entry: &HarnessEntry) -> JsonValue {
    let mut map = BTreeMap::new();
    map.insert("ok".to_string(), JsonValue::Bool(true));
    map.insert("input".to_string(), JsonValue::string(input));
    map.insert("harness".to_string(), JsonValue::string(entry.harness));
    map.insert(
        "provider_id".to_string(),
        match entry.provider_id {
            Some(id) => JsonValue::string(id),
            None => JsonValue::Null,
        },
    );
    map.insert(
        "tier".to_string(),
        match entry.tier {
            Some(tier) => JsonValue::string(tier.as_str()),
            None => JsonValue::Null,
        },
    );
    map.insert("spawnable".to_string(), JsonValue::Bool(entry.spawnable));
    map.insert("kind".to_string(), JsonValue::string(entry.kind));
    map.insert(
        "aliases".to_string(),
        JsonValue::Array(
            entry
                .aliases
                .iter()
                .map(|alias| JsonValue::string(*alias))
                .collect(),
        ),
    );
    JsonValue::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_harnesses_and_providers_bidirectionally() {
        let pairs = [
            ("claude-code", "claude-code", Some("claude"), true),
            ("claude_cli", "claude-code", Some("claude"), true),
            ("claude", "claude-code", Some("claude"), true),
            ("codex", "codex", Some("codex"), true),
            ("codex_cli", "codex", Some("codex"), true),
            ("gemini", "gemini", Some("gemini"), true),
            ("gemini_cli", "gemini", Some("gemini"), true),
            ("grok", "grok", Some("grok"), true),
            ("cursor", "cursor", Some("cursor"), true),
            ("opencode", "opencode", Some("opencode"), true),
            ("acp", "acp", Some("generic-acp"), true),
            ("generic-acp", "acp", Some("generic-acp"), true),
            ("agy", "agy", Some("agy"), false),
            ("ollama", "ollama", None, false),
            ("lmstudio", "lmstudio", None, false),
        ];

        for (input, expected_harness, expected_provider, expected_spawnable) in pairs {
            let entry = resolve_harness(input).expect("known harness");
            assert_eq!(entry.harness, expected_harness);
            assert_eq!(entry.provider_id, expected_provider);
            assert_eq!(entry.spawnable, expected_spawnable);
        }
    }

    #[test]
    fn classifies_local_endpoints() {
        for local in ["ollama", "lmstudio"] {
            let entry = resolve_harness(local).expect("local endpoint");
            assert!(!entry.spawnable);
            assert_eq!(entry.kind, "local_endpoint");
            assert_eq!(entry.provider_id, None);
        }
    }

    #[test]
    fn rejects_unknown_harness() {
        let err = resolve_harness("unknown-agent").expect_err("unknown harness must fail");
        assert_eq!(err.code, "unknown_harness");
    }
}
