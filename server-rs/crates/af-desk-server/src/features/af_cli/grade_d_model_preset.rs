use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::mcp_schema_compat::{is_class_b_off, is_class_b_off_value as parse_class_b_off_env};
use crate::providers::SupportedProvider;

/// Unship Trigger: remove this module once `af` natively supports macOS `--managed` (`afdesk/7`) model and effort pinning.
pub const UNSHIP_TRIGGER: &str = "Remove when af macOS --managed (afdesk/7) natively enforces worker model and effort without K27 --exec-arg.";

const MAX_MODEL_LEN: usize = 128;
const MAX_EFFORT_LEN: usize = 32;

/// Pinned worker `(provider, model, effort)` specification for macOS Grade D K27 `--exec-arg` mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GradeDModelSpec {
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
}

/// Pinned K27 `--exec-arg` payload for an `af start` invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GradeDExecArgs {
    pub raw_args: Vec<String>,
    pub exec_arg_pairs: Vec<String>,
}

/// Explicit compile-time resolution forcing callers to handle `AFDESK_B_OFF=1` without silent model substitution.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GradeDExecResolution {
    Pinned(GradeDExecArgs),
    BypassedByClassBOff,
}

/// Validation and provider-support errors for Grade D model preset resolution.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GradeDPresetError {
    #[error("unsupported af coding provider '{provider}': silent substitution is forbidden")]
    UnsupportedAfCodingProvider { provider: String },
    #[error("model must not be empty")]
    EmptyModel,
    #[error("secret-shaped token rejected in {field}")]
    SecretShapedInput { field: &'static str },
    #[error("invalid {field}: {reason}")]
    InvalidInput {
        field: &'static str,
        reason: &'static str,
    },
}

/// Comparison verdict between a card's pinned model and the runtime-observed model string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelObservationStatus {
    Matched,
    Mismatch,
    Unobserved,
}

fn parse_af_coding_provider(raw: &str) -> Result<SupportedProvider, GradeDPresetError> {
    let normalized = raw.trim().to_ascii_lowercase();
    match SupportedProvider::from_id(&normalized) {
        Ok(provider) if provider.descriptor().capabilities.af_coding_delegation => Ok(provider),
        _ => Err(GradeDPresetError::UnsupportedAfCodingProvider {
            provider: normalized,
        }),
    }
}

fn check_common_security_guards(field: &'static str, value: &str) -> Result<(), GradeDPresetError> {
    if af_redact::contains_known_plaintext_secret_prefix(value)
        || !af_redact::scan_secret_spans(value).spans.is_empty()
        || af_redact::redact_sensitive_text_untruncated(value) != value
    {
        return Err(GradeDPresetError::SecretShapedInput { field });
    }
    if value
        .chars()
        .any(|c| c.is_control() || af_redact::is_bidi_or_invisible_control(c))
    {
        return Err(GradeDPresetError::InvalidInput {
            field,
            reason: "control or invisible character is disallowed",
        });
    }
    if value.chars().any(char::is_whitespace) {
        return Err(GradeDPresetError::InvalidInput {
            field,
            reason: "whitespace is disallowed",
        });
    }
    if value.starts_with('-') {
        return Err(GradeDPresetError::InvalidInput {
            field,
            reason: "leading '-' flag injection is disallowed",
        });
    }
    Ok(())
}

fn validate_model(raw: &str) -> Result<String, GradeDPresetError> {
    if raw.is_empty() {
        return Err(GradeDPresetError::EmptyModel);
    }
    check_common_security_guards("model", raw)?;
    if raw.len() > MAX_MODEL_LEN {
        return Err(GradeDPresetError::InvalidInput {
            field: "model",
            reason: "exceeds maximum length",
        });
    }
    if raw.contains("..") {
        return Err(GradeDPresetError::InvalidInput {
            field: "model",
            reason: "parent traversal sequence is disallowed",
        });
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'/' | b'@'))
    {
        return Err(GradeDPresetError::InvalidInput {
            field: "model",
            reason: "contains disallowed character",
        });
    }
    Ok(raw.to_string())
}

fn validate_effort(raw: Option<&str>) -> Result<Option<String>, GradeDPresetError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if val.is_empty() {
        return Ok(None);
    }
    check_common_security_guards("effort", val)?;
    if val.len() > MAX_EFFORT_LEN {
        return Err(GradeDPresetError::InvalidInput {
            field: "effort",
            reason: "exceeds maximum length",
        });
    }
    if !val
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(GradeDPresetError::InvalidInput {
            field: "effort",
            reason: "contains disallowed character",
        });
    }
    Ok(Some(val.to_string()))
}

fn wrap_exec_arg_pairs(raw_args: &[String]) -> Vec<String> {
    raw_args
        .iter()
        .flat_map(|arg| ["--exec-arg".to_string(), arg.clone()])
        .collect()
}

/// Resolves a Grade D `(provider, model, effort)` spec into an explicit `GradeDExecResolution`.
pub fn build_grade_d_exec_args_with_passthrough(
    spec: &GradeDModelSpec,
    class_b_off: bool,
) -> Result<GradeDExecResolution, GradeDPresetError> {
    let provider = parse_af_coding_provider(&spec.provider)?;
    let model = validate_model(&spec.model)?;
    let effort = validate_effort(spec.effort.as_deref())?;

    if class_b_off {
        return Ok(GradeDExecResolution::BypassedByClassBOff);
    }

    let raw_args = match provider {
        SupportedProvider::Claude => {
            let mut args = vec!["--model".to_string(), model];
            if let Some(eff) = effort {
                args.push("--effort".to_string());
                args.push(eff);
            }
            args
        }
        SupportedProvider::Codex => {
            let mut args = vec!["-m".to_string(), model];
            if let Some(eff) = effort {
                args.push("-c".to_string());
                args.push(format!("model_reasoning_effort=\"{eff}\""));
            }
            args
        }
        #[cfg(feature = "synthetic-provider")]
        SupportedProvider::Synthetic => {
            let mut args = vec!["--model".to_string(), model];
            if provider.descriptor().models.reasoning_effort
                && let Some(eff) = effort
            {
                args.push("--effort".to_string());
                args.push(eff);
            }
            args
        }
        _ => {
            return Err(GradeDPresetError::UnsupportedAfCodingProvider {
                provider: provider.id().to_string(),
            });
        }
    };
    let exec_arg_pairs = wrap_exec_arg_pairs(&raw_args);
    Ok(GradeDExecResolution::Pinned(GradeDExecArgs {
        raw_args,
        exec_arg_pairs,
    }))
}

/// Compares a card's pinned model string against an observed runtime model string.
#[cfg(test)]
pub fn evaluate_model_observation(
    pinned_model: &str,
    observed_model: Option<&str>,
) -> ModelObservationStatus {
    let Some(observed) = observed_model.map(str::trim).filter(|s| !s.is_empty()) else {
        return ModelObservationStatus::Unobserved;
    };
    let pinned = pinned_model.trim();
    if pinned.is_empty() {
        return ModelObservationStatus::Mismatch;
    }
    if pinned.eq_ignore_ascii_case(observed) {
        ModelObservationStatus::Matched
    } else {
        ModelObservationStatus::Mismatch
    }
}

/// Compares a `GradeDModelSpec`'s pinned model against an observed runtime model string.
#[cfg(test)]
pub fn evaluate_spec_observation(
    spec: &GradeDModelSpec,
    observed_model: Option<&str>,
) -> ModelObservationStatus {
    evaluate_model_observation(&spec.model, observed_model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_maps_model_and_optional_effort_to_k27_exec_args() {
        let with_effort = GradeDModelSpec {
            provider: "claude".to_string(),
            model: "claude-opus-4-6".to_string(),
            effort: Some("high".to_string()),
        };
        let GradeDExecResolution::Pinned(out) =
            build_grade_d_exec_args_with_passthrough(&with_effort, false)
                .expect("claude preset with effort")
        else {
            panic!("expected Pinned resolution");
        };
        assert_eq!(
            out.raw_args,
            vec!["--model", "claude-opus-4-6", "--effort", "high"]
        );
        assert_eq!(
            out.exec_arg_pairs,
            vec![
                "--exec-arg",
                "--model",
                "--exec-arg",
                "claude-opus-4-6",
                "--exec-arg",
                "--effort",
                "--exec-arg",
                "high",
            ]
        );

        let model_only = GradeDModelSpec {
            provider: "Claude".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            effort: None,
        };
        let GradeDExecResolution::Pinned(out_only) =
            build_grade_d_exec_args_with_passthrough(&model_only, false)
                .expect("claude preset without effort")
        else {
            panic!("expected Pinned resolution");
        };
        assert_eq!(out_only.raw_args, vec!["--model", "claude-sonnet-4-5"]);
        assert_eq!(
            out_only.exec_arg_pairs,
            vec!["--exec-arg", "--model", "--exec-arg", "claude-sonnet-4-5"]
        );
    }

    #[test]
    fn codex_maps_model_and_optional_reasoning_effort_to_k27_exec_args() {
        let with_effort = GradeDModelSpec {
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            effort: Some("xhigh".to_string()),
        };
        let GradeDExecResolution::Pinned(out) =
            build_grade_d_exec_args_with_passthrough(&with_effort, false)
                .expect("codex preset with effort")
        else {
            panic!("expected Pinned resolution");
        };
        assert_eq!(
            out.raw_args,
            vec!["-m", "gpt-5.4", "-c", "model_reasoning_effort=\"xhigh\""]
        );
        assert_eq!(
            out.exec_arg_pairs,
            vec![
                "--exec-arg",
                "-m",
                "--exec-arg",
                "gpt-5.4",
                "--exec-arg",
                "-c",
                "--exec-arg",
                "model_reasoning_effort=\"xhigh\"",
            ]
        );

        let model_only = GradeDModelSpec {
            provider: "CODEX".to_string(),
            model: "o3-mini".to_string(),
            effort: Some(String::new()),
        };
        let GradeDExecResolution::Pinned(out_only) =
            build_grade_d_exec_args_with_passthrough(&model_only, false)
                .expect("codex preset with empty effort")
        else {
            panic!("expected Pinned resolution");
        };
        assert_eq!(out_only.raw_args, vec!["-m", "o3-mini"]);
    }

    #[test]
    fn agy_and_unknown_providers_fail_honestly_without_substitution() {
        for provider in ["agy", "AGY", "gemini", "unknown-provider", ""] {
            let spec = GradeDModelSpec {
                provider: provider.to_string(),
                model: "gemini-3-pro".to_string(),
                effort: Some("high".to_string()),
            };
            assert!(
                matches!(
                    build_grade_d_exec_args_with_passthrough(&spec, false),
                    Err(GradeDPresetError::UnsupportedAfCodingProvider { .. })
                ),
                "provider '{provider}' must return UnsupportedAfCodingProvider"
            );
            assert!(
                matches!(
                    build_grade_d_exec_args_with_passthrough(&spec, true),
                    Err(GradeDPresetError::UnsupportedAfCodingProvider { .. })
                ),
                "provider '{provider}' must still be rejected even when AFDESK_B_OFF=1"
            );
        }
    }

    #[test]
    fn class_b_off_returns_explicit_bypassed_variant_without_empty_args() {
        assert!(parse_class_b_off_env(Some("1")));
        assert!(parse_class_b_off_env(Some(" 1 ")));
        assert!(!parse_class_b_off_env(Some("0")));
        assert!(!parse_class_b_off_env(None));

        let spec = GradeDModelSpec {
            provider: "claude".to_string(),
            model: "claude-opus-4-6".to_string(),
            effort: Some("high".to_string()),
        };
        let resolution =
            build_grade_d_exec_args_with_passthrough(&spec, true).expect("class_b_off resolution");
        assert_eq!(resolution, GradeDExecResolution::BypassedByClassBOff);
    }

    #[test]
    fn security_guards_reject_flag_shaped_values_secrets_and_injections() {
        let flag_model = GradeDModelSpec {
            provider: "claude".to_string(),
            model: "--model-override".to_string(),
            effort: None,
        };
        assert_eq!(
            build_grade_d_exec_args_with_passthrough(&flag_model, false),
            Err(GradeDPresetError::InvalidInput {
                field: "model",
                reason: "leading '-' flag injection is disallowed",
            })
        );

        let split_effort = GradeDModelSpec {
            provider: "claude".to_string(),
            model: "claude-opus-4-6".to_string(),
            effort: Some("high --model=haiku".to_string()),
        };
        assert_eq!(
            build_grade_d_exec_args_with_passthrough(&split_effort, false),
            Err(GradeDPresetError::InvalidInput {
                field: "effort",
                reason: "whitespace is disallowed",
            })
        );

        let secret_prefix = af_redact::KNOWN_PLAINTEXT_SECRET_PREFIXES[0];
        let secret_model = GradeDModelSpec {
            provider: "claude".to_string(),
            model: format!("{secret_prefix}0123456789abcdef0123456789"),
            effort: None,
        };
        assert_eq!(
            build_grade_d_exec_args_with_passthrough(&secret_model, false),
            Err(GradeDPresetError::SecretShapedInput { field: "model" })
        );

        let secret_effort = GradeDModelSpec {
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            effort: Some(format!("{secret_prefix}abcdef0123456789abcdef")),
        };
        assert_eq!(
            build_grade_d_exec_args_with_passthrough(&secret_effort, false),
            Err(GradeDPresetError::SecretShapedInput { field: "effort" })
        );

        for bad_model in [
            "claude opus",
            "claude-opus\n--model",
            "claude-opus\0evil",
            "--model",
            "claude\"evil",
            "a/../b",
        ] {
            let spec = GradeDModelSpec {
                provider: "claude".to_string(),
                model: bad_model.to_string(),
                effort: None,
            };
            assert!(
                matches!(
                    build_grade_d_exec_args_with_passthrough(&spec, false),
                    Err(GradeDPresetError::InvalidInput { field: "model", .. })
                ),
                "expected InvalidInput for model={bad_model:?}"
            );
        }

        for bad_effort in [
            "high low",
            "high\"\napproval_policy=\"never",
            "high\0",
            "-high",
            "high;rm",
        ] {
            let spec = GradeDModelSpec {
                provider: "codex".to_string(),
                model: "gpt-5.4".to_string(),
                effort: Some(bad_effort.to_string()),
            };
            assert!(
                matches!(
                    build_grade_d_exec_args_with_passthrough(&spec, false),
                    Err(GradeDPresetError::InvalidInput {
                        field: "effort",
                        ..
                    })
                ),
                "expected InvalidInput for effort={bad_effort:?}"
            );
        }

        let empty_model = GradeDModelSpec {
            provider: "claude".to_string(),
            model: String::new(),
            effort: None,
        };
        assert_eq!(
            build_grade_d_exec_args_with_passthrough(&empty_model, false),
            Err(GradeDPresetError::EmptyModel)
        );
    }

    #[cfg(feature = "synthetic-provider")]
    #[test]
    fn synthetic_coding_provider_maps_model_without_hardcoded_enum() {
        let spec = GradeDModelSpec {
            provider: "synthetic".to_string(),
            model: "synthetic-1".to_string(),
            effort: Some("high".to_string()),
        };
        let GradeDExecResolution::Pinned(out) =
            build_grade_d_exec_args_with_passthrough(&spec, false).expect("synthetic preset")
        else {
            panic!("expected Pinned resolution");
        };
        assert_eq!(out.raw_args, vec!["--model", "synthetic-1"]);
        assert_eq!(
            out.exec_arg_pairs,
            vec!["--exec-arg", "--model", "--exec-arg", "synthetic-1"]
        );
    }

    #[test]
    fn model_observation_status_covers_matched_mismatch_and_unobserved() {
        assert_eq!(
            evaluate_model_observation("claude-opus-4-6", Some("claude-opus-4-6")),
            ModelObservationStatus::Matched
        );
        assert_eq!(
            evaluate_model_observation("claude-opus-4-6", Some(" CLAUDE-OPUS-4-6 ")),
            ModelObservationStatus::Matched
        );
        assert_eq!(
            evaluate_model_observation("claude-opus-4-6", Some("claude-haiku-4-5")),
            ModelObservationStatus::Mismatch
        );
        assert_eq!(
            evaluate_model_observation("", Some("claude-opus-4-6")),
            ModelObservationStatus::Mismatch
        );
        assert_eq!(
            evaluate_model_observation("claude-opus-4-6", None),
            ModelObservationStatus::Unobserved
        );
        assert_eq!(
            evaluate_model_observation("claude-opus-4-6", Some("   ")),
            ModelObservationStatus::Unobserved
        );

        let spec = GradeDModelSpec {
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            effort: Some("high".to_string()),
        };
        assert_eq!(
            evaluate_spec_observation(&spec, Some("gpt-5.4")),
            ModelObservationStatus::Matched
        );
        assert_eq!(
            evaluate_spec_observation(&spec, Some("gpt-4.1")),
            ModelObservationStatus::Mismatch
        );
        assert_eq!(
            evaluate_spec_observation(&spec, None),
            ModelObservationStatus::Unobserved
        );
    }
}
