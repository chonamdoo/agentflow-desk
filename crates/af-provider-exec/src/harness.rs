use std::collections::BTreeMap;

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonValue};
use crate::scope::{self, ProviderTier};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessEntry {
    pub harness: &'static str,
    pub provider_id: Option<&'static str>,
    pub spawnable: bool,
    pub kind: &'static str,
    pub aliases: &'static [&'static str],
}

impl HarnessEntry {
    pub fn tier(&self) -> Option<ProviderTier> {
        self.provider_id.and_then(scope::tier_for_provider)
    }
}

const HARNESS_TABLE: &[HarnessEntry] = &[
    HarnessEntry {
        harness: "claude-code",
        provider_id: Some("claude"),
        spawnable: true,
        kind: "provider",
        aliases: &["claude-code", "claude_cli", "claude"],
    },
    HarnessEntry {
        harness: "codex",
        provider_id: Some("codex"),
        spawnable: true,
        kind: "provider",
        aliases: &["codex", "codex_cli"],
    },
    HarnessEntry {
        harness: "grok",
        provider_id: Some("grok"),
        spawnable: true,
        kind: "provider",
        aliases: &["grok"],
    },
    HarnessEntry {
        harness: "cursor",
        provider_id: Some("cursor"),
        spawnable: true,
        kind: "provider",
        aliases: &["cursor"],
    },
    HarnessEntry {
        harness: "opencode",
        provider_id: Some("opencode"),
        spawnable: true,
        kind: "provider",
        aliases: &["opencode"],
    },
    HarnessEntry {
        harness: "agy",
        provider_id: Some("agy"),
        spawnable: true,
        kind: "provider",
        aliases: &["agy"],
    },
    HarnessEntry {
        harness: "acp",
        provider_id: Some("generic-acp"),
        spawnable: true,
        kind: "provider",
        aliases: &["acp", "generic-acp"],
    },
    HarnessEntry {
        harness: "ollama",
        provider_id: None,
        spawnable: false,
        kind: "local_endpoint",
        aliases: &["ollama"],
    },
    HarnessEntry {
        harness: "lmstudio",
        provider_id: None,
        spawnable: false,
        kind: "local_endpoint",
        aliases: &["lmstudio"],
    },
    HarnessEntry {
        harness: "openai-compat",
        provider_id: None,
        spawnable: false,
        kind: "http_endpoint",
        aliases: &["openai-compat", "openai_compat"],
    },
    HarnessEntry {
        harness: "http-media",
        provider_id: None,
        spawnable: false,
        kind: "http_endpoint",
        aliases: &["http-media", "http_media"],
    },
];

pub fn resolve_harness(name: &str) -> ExecResult<HarnessEntry> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ExecError::invalid_args("harness name must not be empty"));
    }

    for entry in HARNESS_TABLE {
        if entry
            .aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(trimmed))
        {
            return Ok(*entry);
        }
    }

    Err(ExecError::new(
        "unknown_harness",
        error::concat_parts(&["unknown harness or provider '", name, "'"]),
        2,
    )
    .with_detail("input", JsonValue::string(name)))
}

pub fn write_resolution_json(input: &str, entry: &HarnessEntry, out: &mut String) {
    out.push_str(r#"{"aliases":["#);
    for (index, alias) in entry.aliases.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        json::write_escaped_string(alias, out);
    }
    out.push_str(r#"],"harness":""#);
    out.push_str(entry.harness);
    out.push_str(r#"","input":"#);
    json::write_escaped_string(input, out);
    out.push_str(r#","kind":""#);
    out.push_str(entry.kind);
    out.push_str(r#"","ok":true,"provider_id":"#);
    match entry.provider_id {
        Some(id) => json::write_escaped_string(id, out),
        None => out.push_str("null"),
    }
    out.push_str(r#","spawnable":"#);
    out.push_str(if entry.spawnable { "true" } else { "false" });
    out.push_str(r#","tier":"#);
    match entry.tier() {
        Some(tier) => json::write_escaped_string(tier.as_str(), out),
        None => out.push_str("null"),
    }
    out.push('}');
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
        match entry.tier() {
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
            (
                "claude-code",
                "claude-code",
                Some("claude"),
                Some(ProviderTier::Scoped),
                true,
                "provider",
            ),
            (
                "claude_cli",
                "claude-code",
                Some("claude"),
                Some(ProviderTier::Scoped),
                true,
                "provider",
            ),
            (
                "claude",
                "claude-code",
                Some("claude"),
                Some(ProviderTier::Scoped),
                true,
                "provider",
            ),
            (
                "codex",
                "codex",
                Some("codex"),
                Some(ProviderTier::Scoped),
                true,
                "provider",
            ),
            (
                "codex_cli",
                "codex",
                Some("codex"),
                Some(ProviderTier::Scoped),
                true,
                "provider",
            ),
            (
                "grok",
                "grok",
                Some("grok"),
                Some(ProviderTier::Unscoped),
                true,
                "provider",
            ),
            (
                "cursor",
                "cursor",
                Some("cursor"),
                Some(ProviderTier::Unscoped),
                true,
                "provider",
            ),
            (
                "opencode",
                "opencode",
                Some("opencode"),
                Some(ProviderTier::Unscoped),
                true,
                "provider",
            ),
            (
                "acp",
                "acp",
                Some("generic-acp"),
                Some(ProviderTier::Unscoped),
                true,
                "provider",
            ),
            (
                "generic-acp",
                "acp",
                Some("generic-acp"),
                Some(ProviderTier::Unscoped),
                true,
                "provider",
            ),
            (
                "agy",
                "agy",
                Some("agy"),
                Some(ProviderTier::Unscoped),
                true,
                "provider",
            ),
            ("ollama", "ollama", None, None, false, "local_endpoint"),
            ("lmstudio", "lmstudio", None, None, false, "local_endpoint"),
            (
                "openai-compat",
                "openai-compat",
                None,
                None,
                false,
                "http_endpoint",
            ),
            (
                "openai_compat",
                "openai-compat",
                None,
                None,
                false,
                "http_endpoint",
            ),
            (
                "http-media",
                "http-media",
                None,
                None,
                false,
                "http_endpoint",
            ),
            (
                "http_media",
                "http-media",
                None,
                None,
                false,
                "http_endpoint",
            ),
        ];

        for (
            input,
            expected_harness,
            expected_provider,
            expected_tier,
            expected_spawnable,
            expected_kind,
        ) in pairs
        {
            let entry = resolve_harness(input).expect("known harness");
            assert_eq!(entry.harness, expected_harness);
            assert_eq!(entry.provider_id, expected_provider);
            assert_eq!(entry.tier(), expected_tier);
            assert_eq!(entry.spawnable, expected_spawnable);
            assert_eq!(entry.kind, expected_kind);
        }
    }

    #[test]
    fn classifies_local_endpoints() {
        for local in ["ollama", "lmstudio"] {
            let entry = resolve_harness(local).expect("local endpoint");
            assert!(!entry.spawnable);
            assert_eq!(entry.kind, "local_endpoint");
            assert_eq!(entry.provider_id, None);
            assert_eq!(entry.tier(), None);
        }
    }

    #[test]
    fn classifies_http_endpoints_and_refuses_scope() {
        for (input, expected_harness) in [
            ("openai-compat", "openai-compat"),
            ("openai_compat", "openai-compat"),
            ("  OPENAI-COMPAT ", "openai-compat"),
            ("http-media", "http-media"),
            ("http_media", "http-media"),
            ("  HTTP_MEDIA\t", "http-media"),
        ] {
            let entry = resolve_harness(input).expect("http endpoint");
            assert_eq!(entry.harness, expected_harness);
            assert!(!entry.spawnable);
            assert_eq!(entry.kind, "http_endpoint");
            assert_eq!(entry.provider_id, None);
            assert_eq!(entry.tier(), None);

            let formatted = format_resolution(input, &entry);
            let obj = formatted.as_object().expect("resolution object");
            assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
            assert_eq!(
                obj.get("harness").and_then(JsonValue::as_str),
                Some(expected_harness)
            );
            assert_eq!(obj.get("provider_id"), Some(&JsonValue::Null));
            assert_eq!(obj.get("tier"), Some(&JsonValue::Null));
            assert_eq!(obj.get("spawnable"), Some(&JsonValue::Bool(false)));
            assert_eq!(
                obj.get("kind").and_then(JsonValue::as_str),
                Some("http_endpoint")
            );
        }

        for provider in ["openai-compat", "http-media"] {
            for scoped in [false, true] {
                let err = scope::check_scope(provider, scoped)
                    .expect_err("http endpoint must never pass check_scope");
                assert_eq!(err.code, "unknown_provider");
                assert_eq!(err.exit_code, 2);
            }
        }
    }

    #[test]
    fn rejects_unknown_harness() {
        let err = resolve_harness("unknown-agent").expect_err("unknown harness must fail");
        assert_eq!(err.code, "unknown_harness");
    }
}
