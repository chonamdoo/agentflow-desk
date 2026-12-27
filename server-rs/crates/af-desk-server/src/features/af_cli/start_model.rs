use serde_json::Value;

use crate::providers::SupportedProvider;

pub(crate) const MANAGED_COST_UNOBSERVED: &str = "managed_cost_unobserved";

const CORE_FAMILY_ALIASES: [&str; 3] = ["fable", "opus", "sonnet"];

pub(crate) type StartModelRefusal = (&'static str, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartModelArgs {
    pub(crate) provider: SupportedProvider,
    pub(crate) worker_model: String,
}

pub(crate) fn is_valid_managed_worker_model_name(
    provider: SupportedProvider,
    name: &str,
) -> bool {
    let bytes = name.as_bytes();
    let is_alias = CORE_FAMILY_ALIASES
        .iter()
        .chain(provider.provider_id().registration().model_aliases.iter())
        .any(|alias| alias.eq_ignore_ascii_case(name));
    (3..=128).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(b))
        && !is_alias
        && !af_redact::core_token_pattern(name)
}

fn body_text<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn requested_start_model(body: &Value) -> Option<String> {
    let model = body_text(body, "model").filter(|m| !m.eq_ignore_ascii_case("default"))?;
    Some(model.strip_prefix("worker=").unwrap_or(model).to_string())
}

fn invalid_request(message: String) -> StartModelRefusal {
    ("invalid_request", message)
}

pub(crate) fn select_start_model(
    body: &Value,
    resolve: &dyn Fn(SupportedProvider, &str) -> Option<String>,
) -> Result<Option<StartModelArgs>, StartModelRefusal> {
    let Some(requested) = requested_start_model(body) else {
        return Ok(None);
    };
    if requested.contains('=') {
        return Err(invalid_request(
            "`model`에는 `worker=` 말고 다른 역할을 붙일 수 없습니다.".to_string(),
        ));
    }
    if requested.contains(':') {
        return Err(invalid_request(
            "`model` 이름에는 `:`를 넣을 수 없습니다. 프로바이더는 `provider`로 보냅니다."
                .to_string(),
        ));
    }
    let provider = body_text(body, "provider")
        .and_then(|raw| SupportedProvider::from_id(raw).ok())
        .ok_or_else(|| {
            invalid_request(
                "모델을 고른 `af start`에는 알려진 `provider`가 필요합니다.".to_string(),
            )
        })?;
    let name = resolve(provider, &requested).unwrap_or(requested);
    if !is_valid_managed_worker_model_name(provider, &name) {
        return Err(invalid_request(format!(
            "모델 이름 '{name}'은 관리 모드 워커 형식(3–128자, 영숫자로 시작, [A-Za-z0-9._-], 별칭·비밀 모양 금지)에 맞지 않습니다."
        )));
    }
    Ok(Some(StartModelArgs {
        provider,
        worker_model: format!("worker={}:{name}", provider.id()),
    }))
}

pub(crate) fn managed_cost_is_unobserved(provider: SupportedProvider) -> bool {
    provider.descriptor().af_worker.managed_cost_unobserved
}

pub(crate) fn codex_managed_start_refusal(argv: &[String]) -> Option<StartModelRefusal> {
    let provider = crate::policy_shadow::extract_explicit_flag_value(argv, "--provider")
        .and_then(|raw| SupportedProvider::from_id(raw).ok())?;
    let managed = argv.iter().any(|a| a == "--managed");
    (managed_cost_is_unobserved(provider) && managed).then(|| {
        (
            MANAGED_COST_UNOBSERVED,
            format!(
                "{} 관리 모드 워커는 비용을 관측하지 않아 `af start`를 부르지 않았습니다. 모델과 관리 모드 없이 {}로 시작하세요.",
                provider.id(),
                provider.id()
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn no_discovery(_: SupportedProvider, _: &str) -> Option<String> {
        None
    }

    fn select(body: Value) -> Result<Option<StartModelArgs>, StartModelRefusal> {
        select_start_model(&body, &no_discovery)
    }

    #[test]
    fn claude_full_model_becomes_managed_provider_qualified_worker_model() {
        let args = select(json!({"provider": "claude", "model": "claude-fable-5-2"}))
            .expect("valid")
            .expect("model");
        assert_eq!(args.provider, SupportedProvider::Claude);
        assert_eq!(args.worker_model, "worker=claude:claude-fable-5-2");
    }

    #[test]
    fn provider_alias_is_normalized_and_worker_prefix_is_stripped_once() {
        let args = select(json!({"provider": "claude-code", "model": "worker=claude-fable-5-2"}))
            .expect("valid")
            .expect("model");
        assert_eq!(args.worker_model, "worker=claude:claude-fable-5-2");
        assert!(matches!(
            select(json!({"provider": "claude", "model": "worker=worker=claude-fable-5-2"})),
            Err(("invalid_request", _))
        ));
    }

    #[test]
    fn empty_or_default_model_emits_no_model() {
        for model in ["", "  ", "default", "DEFAULT"] {
            assert_eq!(
                select(json!({"provider": "claude", "model": model})),
                Ok(None)
            );
        }
        assert_eq!(select(json!({})), Ok(None));
    }

    #[test]
    fn discovered_resolved_id_replaces_the_requested_id() {
        let resolve = |provider: SupportedProvider, id: &str| {
            (provider == SupportedProvider::Claude && id == "opus")
                .then(|| "claude-opus-5-5".to_string())
        };
        let args = select_start_model(&json!({"provider": "claude", "model": "opus"}), &resolve)
            .expect("valid")
            .expect("model");
        assert_eq!(args.worker_model, "worker=claude:claude-opus-5-5");
        assert!(matches!(
            select(json!({"provider": "claude", "model": "opus"})),
            Err(("invalid_request", _))
        ));
    }

    #[test]
    fn missing_or_unknown_provider_with_model_is_invalid_request() {
        for body in [
            json!({"model": "claude-fable-5-2"}),
            json!({"provider": "", "model": "claude-fable-5-2"}),
            json!({"provider": "not-a-provider", "model": "claude-fable-5-2"}),
        ] {
            assert!(matches!(select(body), Err(("invalid_request", _))));
        }
    }

    #[test]
    fn other_role_prefix_or_colon_in_name_is_invalid_request() {
        for model in [
            "reviewer=claude-fable-5-2",
            "worker=reviewer=claude-fable-5-2",
            "claude:claude-fable-5-2",
            "worker=claude:claude-fable-5-2",
        ] {
            assert!(
                matches!(
                    select(json!({"provider": "claude", "model": model})),
                    Err(("invalid_request", _))
                ),
                "{model}"
            );
        }
    }

    #[test]
    fn name_rules_match_pinned_core_start_rs() {
        for ok in [
            "claude-fable-5-2",
            "gpt-5.4",
            "a-1",
            "claude_x-1.0",
            "claude-fable",
            "claude5",
            "carbon",
            &format!("a-1{}", "x".repeat(125)),
        ] {
            assert!(
                is_valid_managed_worker_model_name(SupportedProvider::Claude, ok),
                "{ok}"
            );
        }
        for bad in [
            "a1",
            "ab",
            "-claude-1",
            ".claude-1",
            "claude fable-5",
            "claude/fable-5",
            "claude+fable-5",
            "클로드-5",
            "opus",
            "OPUS",
            "fable",
            "Fable",
            "sonnet",
            "SONNET",
            "haiku",
            "HAIKU",
            "best",
            "BEST",
            "opusplan",
            "OpusPlan",
            "default",
            "DEFAULT",
            &format!("a-1{}", "x".repeat(126)),
        ] {
            assert!(
                !is_valid_managed_worker_model_name(SupportedProvider::Claude, bad),
                "{bad}"
            );
        }
        for ok in ["best", "BEST", "opusplan", "haiku"] {
            assert!(
                is_valid_managed_worker_model_name(SupportedProvider::Codex, ok),
                "codex:{ok}"
            );
            assert!(
                is_valid_managed_worker_model_name(SupportedProvider::Agy, ok),
                "agy:{ok}"
            );
            assert!(
                !is_valid_managed_worker_model_name(SupportedProvider::Claude, ok),
                "claude:{ok}"
            );
        }
        for bad in [
            "default", "DEFAULT", "fable", "Fable", "opus", "OPUS", "sonnet", "SONNET",
        ] {
            assert!(
                !is_valid_managed_worker_model_name(SupportedProvider::Codex, bad),
                "codex:{bad}"
            );
            assert!(
                !is_valid_managed_worker_model_name(SupportedProvider::Agy, bad),
                "agy:{bad}"
            );
        }
    }

    #[test]
    fn secret_shaped_names_are_rejected_like_core() {
        for bad in [
            &format!("sk-ant-{}-1", "a".repeat(10)),
            &format!("sk-{}-1", "a".repeat(20)),
            &format!("sk-proj-{}-1", "a".repeat(20)),
            &format!("ghp_{}-1", "a".repeat(30)),
            &format!("github_pat_{}-1", "a".repeat(30)),
            &format!("glpat-{}-1", "a".repeat(20)),
            &format!("npm_{}-1", "a".repeat(36)),
            &format!("xoxb-{}-1", "a".repeat(10)),
            &format!("AKIA{}-x", "A1".repeat(8)),
            &format!("AIza{}-1", "a".repeat(35)),
            &format!(
                "eyJ{}.{}.{}-1",
                "a".repeat(7),
                "b".repeat(10),
                "c".repeat(10)
            ),
            &format!("m-1-sk-{}", "a".repeat(20)),
        ] {
            assert!(
                !is_valid_managed_worker_model_name(SupportedProvider::Claude, bad),
                "{bad}"
            );
        }
        for ok in [
            &format!("sk-{}-1", "a".repeat(19)),
            &format!("xsk-{}-1", "a".repeat(20)),
            &format!("AKIA{}-1", "a".repeat(16)),
            &format!("eyJ{}.{}-1", "a".repeat(7), "b".repeat(10)),
        ] {
            assert!(
                is_valid_managed_worker_model_name(SupportedProvider::Claude, ok),
                "{ok}"
            );
        }
    }

    #[test]
    fn codex_refusal_needs_explicit_codex_and_managed() {
        let argv = |items: &[&str]| items.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            codex_managed_start_refusal(&argv(&["start", "--provider", "codex", "--managed"]))
                .map(|r| r.0),
            Some(MANAGED_COST_UNOBSERVED)
        );
        assert!(
            codex_managed_start_refusal(&argv(&["start", "--provider", "codex", "t"])).is_none()
        );
        assert!(
            codex_managed_start_refusal(&argv(&["start", "--provider", "claude", "--managed"]))
                .is_none()
        );
        assert!(codex_managed_start_refusal(&argv(&["start", "--managed"])).is_none());
    }
}
