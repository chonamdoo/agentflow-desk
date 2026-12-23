use serde::{Deserialize, Serialize};

pub const RESPONSE_STYLE_PRESETS: &[&str] = &["default", "concise", "friendly", "custom", "none"];
pub const RESPONSE_STYLE_DEFAULT_PRESET: &str = "default";
pub const RESPONSE_STYLE_MAX_CUSTOM_CHARS: usize = 4000;
pub const READ_ALOUD_SUMMARY_MAX_CHARS: usize = 220;
pub const READ_ALOUD_FULL_MAX_CHARS: usize = 5000;
pub const MAX_REVIEW_ROUNDS: u8 = af_policy::review_policy::MAX_REVIEW_ROUNDS;
pub const MAX_FACTORY_FIX_ATTEMPTS: u8 = MAX_REVIEW_ROUNDS - 1;
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 4;
pub const AF_ATTACH_DEFAULT_FAST_EXIT_THRESHOLD_MS: u64 = 10_000;
pub const AF_ATTACH_DEFAULT_MAX_FAST_EXITS: u64 = 3;
pub const AF_ATTACH_DEFAULT_BACKOFF_MS: u64 = 300_000;
pub const AF_ATTACH_DEFAULT_MAX_STALLED_TURNS: u64 = 5;
pub const AF_ATTACH_MAX_STALLED_TURNS_LIMIT: u64 = 100;
pub const AF_ATTACH_SAFE_INTEGER_MAX: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    En,
    Ko,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImageEngineSetting {
    Auto,
    Codex,
    Gemini,
    Openai,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReadAloudContent {
    Summary,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ResponseStylePreset {
    Default,
    Concise,
    Friendly,
    Custom,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AfAttachBackoffSettings {
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub fast_exit_threshold_ms: u64,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub max_fast_exits: u64,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub backoff_ms: u64,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub max_stalled_turns: u64,
}

impl Default for AfAttachBackoffSettings {
    fn default() -> Self {
        Self {
            fast_exit_threshold_ms: AF_ATTACH_DEFAULT_FAST_EXIT_THRESHOLD_MS,
            max_fast_exits: AF_ATTACH_DEFAULT_MAX_FAST_EXITS,
            backoff_ms: AF_ATTACH_DEFAULT_BACKOFF_MS,
            max_stalled_turns: AF_ATTACH_DEFAULT_MAX_STALLED_TURNS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AfProgressSettings {
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub provider_backoff_deadline_ms: u64,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub ci_deadline_ms: u64,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub worker_turn_deadline_ms: u64,
    pub max_retries: u32,
}

impl Default for AfProgressSettings {
    fn default() -> Self {
        Self {
            provider_backoff_deadline_ms: 30 * 60_000,
            ci_deadline_ms: 60 * 60_000,
            worker_turn_deadline_ms: 30 * 60_000,
            max_retries: 3,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_style_presets_match_enum_serialization() {
        let variants = [
            ResponseStylePreset::Default,
            ResponseStylePreset::Concise,
            ResponseStylePreset::Friendly,
            ResponseStylePreset::Custom,
            ResponseStylePreset::None,
        ];
        let encoded: Vec<String> = variants
            .iter()
            .map(|v| {
                serde_json::to_value(v)
                    .expect("encode")
                    .as_str()
                    .expect("str")
                    .to_string()
            })
            .collect();
        let expected: Vec<String> = RESPONSE_STYLE_PRESETS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(encoded, expected);
    }

    #[test]
    fn attach_backoff_defaults_serialize_camel_case() {
        let value = serde_json::to_value(AfAttachBackoffSettings::default()).expect("encode");
        assert_eq!(
            value,
            serde_json::json!({
                "fastExitThresholdMs": 10000,
                "maxFastExits": 3,
                "backoffMs": 300000,
                "maxStalledTurns": 5,
            })
        );
    }
}
