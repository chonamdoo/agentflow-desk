use af_desk_db::is_provider_disabled;
use af_desk_db::settings::disabled_providers_from_settings;
use af_protocol::FactoryWorkerRefusal;
use serde_json::Value;

use crate::providers::SupportedProvider;

const PROVIDER_NOT_SELECTED: &str = "provider_not_selected";
const UNKNOWN_PROVIDER: &str = "unknown_provider";
const PROVIDER_DISABLED: &str = "provider_disabled";
const UNSUPPORTED_AF_CODING_PROVIDER: &str = "unsupported_af_coding_provider";
const ATTACHED_CAPABILITY: &str = "attached";

fn chosen(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
}

pub fn configured_provider<'a>(
    requested: Option<&'a str>,
    project_default: Option<&'a str>,
    settings: &'a Value,
) -> Option<&'a str> {
    chosen(requested)
        .or_else(|| chosen(project_default))
        .or_else(|| {
            chosen(
                settings
                    .pointer("/providers/default")
                    .and_then(Value::as_str),
            )
        })
}

pub fn select_coding_worker(
    requested: Option<&str>,
    project_default: Option<&str>,
    settings: &Value,
) -> Result<SupportedProvider, FactoryWorkerRefusal> {
    let Some(raw) = configured_provider(requested, project_default, settings) else {
        return Err(FactoryWorkerRefusal {
            provider: None,
            code: PROVIDER_NOT_SELECTED.to_string(),
            missing: None,
            message: "코딩 작업자를 골라 주세요.".to_string(),
        });
    };
    let Ok(provider) = SupportedProvider::from_id(raw) else {
        return Err(FactoryWorkerRefusal {
            provider: Some(raw.to_string()),
            code: UNKNOWN_PROVIDER.to_string(),
            missing: None,
            message: format!("등록되지 않은 프로바이더예요: {raw}. 다른 프로바이더를 골라 주세요."),
        });
    };
    let name = provider.descriptor().display_name;
    let refuse = |code: &str, missing: Option<&str>, message: String| FactoryWorkerRefusal {
        provider: Some(provider.id().to_string()),
        code: code.to_string(),
        missing: missing.map(ToString::to_string),
        message,
    };
    if is_provider_disabled(provider.id(), &disabled_providers_from_settings(settings)) {
        return Err(refuse(
            PROVIDER_DISABLED,
            None,
            format!("{name}이(가) 꺼져 있어요. 설정에서 켤 수 있어요."),
        ));
    }
    if !provider.descriptor().capabilities.af_coding_delegation {
        return Err(refuse(
            UNSUPPORTED_AF_CODING_PROVIDER,
            Some(ATTACHED_CAPABILITY),
            format!(
                "{name}은(는) 코딩 작업자로 쓸 수 없어요. 없는 기능: 세션 붙이기. 다른 프로바이더를 골라 주세요."
            ),
        ));
    }
    Ok(provider)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunProvider {
    Recorded(SupportedProvider),
    Unrecorded(SupportedProvider),
}

pub fn observed_run_provider(
    board_provider: Option<&str>,
    configured: Option<&str>,
) -> Option<RunProvider> {
    let Some(raw) = board_provider else {
        return SupportedProvider::unrecorded_worker().map(RunProvider::Unrecorded);
    };
    let provider = SupportedProvider::from_id(raw).ok()?;
    let configured = configured.and_then(|id| SupportedProvider::from_id(id).ok());
    if provider.descriptor().unrecorded_worker && configured != Some(provider) {
        return Some(RunProvider::Unrecorded(provider));
    }
    Some(RunProvider::Recorded(provider))
}

pub fn unrecorded_run_notice(provider: SupportedProvider, blocked: Option<&str>) -> String {
    let name = provider.descriptor().display_name;
    let reason = match blocked {
        None | Some("backed_off" | "stalled") => {
            return format!("프로바이더 기록이 없는 작업이라 {name}이(가) 이어서 해요.");
        }
        Some("no_scope") => {
            "실행 범위가 없어요. 이 작업을 중단한 뒤 다시 시도해 주세요.".to_string()
        }
        Some("needs_interactive_session") => {
            "자동 권한 설정이 없어요. 터미널에서 이어 가거나, 중단한 뒤 다시 시도해 주세요."
                .to_string()
        }
        Some("provider_not_locked") => {
            format!("{name} 실행 파일을 다시 등록해 주세요: af tools resolve")
        }
        Some(code) => {
            format!("작업자를 붙이지 못했어요({code}). 이 작업을 중단한 뒤 다시 시도해 주세요.")
        }
    };
    format!("프로바이더 기록이 없는 작업을 {name}이(가) 이어 갈 수 없어요. {reason}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const UNSEEN: &str = "provider-from-the-future";

    fn settings(default: Value, disabled: Value) -> Value {
        json!({ "providers": { "default": default, "disabled": disabled } })
    }

    #[test]
    fn every_registered_provider_is_selected_or_refused_by_its_own_capability() {
        let settings = settings(json!(null), json!([]));
        let mut accepted = 0;
        for provider in SupportedProvider::ALL {
            let result = select_coding_worker(None, Some(provider.id()), &settings);
            if provider.descriptor().capabilities.af_coding_delegation {
                accepted += 1;
                assert_eq!(result, Ok(provider));
            } else {
                let refusal = result.expect_err("unsupported provider");
                assert_eq!(refusal.provider.as_deref(), Some(provider.id()));
                assert_eq!(refusal.code, "unsupported_af_coding_provider");
                assert_eq!(refusal.missing.as_deref(), Some("attached"));
                assert!(refusal.message.contains(provider.descriptor().display_name));
            }
        }
        assert!(accepted > 0);
    }

    #[test]
    fn unseen_provider_is_refused_by_name_and_never_replaced() {
        let registered = settings(json!(SupportedProvider::ALL[0].id()), json!([]));
        let refusal =
            select_coding_worker(None, Some(UNSEEN), &registered).expect_err("unseen provider");
        assert_eq!(refusal.provider.as_deref(), Some(UNSEEN));
        assert_eq!(refusal.code, "unknown_provider");
        assert_eq!(refusal.missing, None);
        assert!(refusal.message.contains(UNSEEN));
    }

    #[test]
    fn a_disabled_provider_is_refused_and_enabling_it_selects_it() {
        for provider in SupportedProvider::ALL {
            let off = settings(json!(null), json!([provider.id()]));
            let refusal = select_coding_worker(None, Some(provider.id()), &off)
                .expect_err("disabled provider");
            assert_eq!(refusal.code, "provider_disabled");
            assert_eq!(refusal.provider.as_deref(), Some(provider.id()));
            let on = settings(json!(null), json!([]));
            assert_eq!(
                select_coding_worker(None, Some(provider.id()), &on).is_ok(),
                provider.descriptor().capabilities.af_coding_delegation
            );
        }
    }

    #[test]
    fn request_then_project_then_global_default_decides() {
        let project = SupportedProvider::ALL[0].id();
        let fallback = SupportedProvider::ALL[1].id();
        let global = settings(json!(fallback), json!([]));
        assert_eq!(
            configured_provider(Some(UNSEEN), Some(project), &global),
            Some(UNSEEN)
        );
        assert_eq!(
            configured_provider(None, Some(project), &global),
            Some(project)
        );
        assert_eq!(
            configured_provider(None, Some(" "), &global),
            Some(fallback)
        );
        let refusal = select_coding_worker(None, None, &settings(json!("auto"), json!([])))
            .expect_err("nothing selected");
        assert_eq!(refusal.code, "provider_not_selected");
        assert_eq!(refusal.provider, None);
    }

    #[test]
    fn exactly_one_provider_takes_over_unrecorded_runs() {
        let takers: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter(|provider| provider.descriptor().unrecorded_worker)
            .collect();
        assert_eq!(takers.len(), 1);
        assert_eq!(SupportedProvider::unrecorded_worker(), Some(takers[0]));
        assert!(takers[0].descriptor().capabilities.af_coding_delegation);
    }

    #[test]
    fn board_provider_counts_as_a_record_unless_it_may_be_the_core_fallback() {
        let fallback = SupportedProvider::unrecorded_worker().expect("fallback worker");
        assert_eq!(
            observed_run_provider(None, Some(fallback.id())),
            Some(RunProvider::Unrecorded(fallback))
        );
        assert_eq!(observed_run_provider(Some(UNSEEN), None), None);
        for provider in SupportedProvider::ALL {
            assert_eq!(
                observed_run_provider(Some(provider.id()), Some(provider.id())),
                Some(RunProvider::Recorded(provider))
            );
            let expected = if provider == fallback {
                RunProvider::Unrecorded(provider)
            } else {
                RunProvider::Recorded(provider)
            };
            assert_eq!(
                observed_run_provider(Some(provider.id()), Some(UNSEEN)),
                Some(expected)
            );
        }
    }

    #[test]
    fn a_blocked_unrecorded_run_says_why_and_what_to_do() {
        let worker = SupportedProvider::unrecorded_worker().expect("fallback worker");
        let name = worker.descriptor().display_name;
        assert!(unrecorded_run_notice(worker, None).contains("이어서 해요"));
        for code in [
            "no_scope",
            "needs_interactive_session",
            "provider_not_locked",
            "code_from_the_future",
        ] {
            let text = unrecorded_run_notice(worker, Some(code));
            assert!(
                text.contains(name) && text.contains("이어 갈 수 없어요"),
                "{text}"
            );
            assert!(text.contains("주세요"), "{text}");
        }
    }
}
