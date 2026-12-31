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

pub fn select_enabled_provider(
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
    if is_provider_disabled(provider.id(), &disabled_providers_from_settings(settings)) {
        return Err(FactoryWorkerRefusal {
            provider: Some(provider.id().to_string()),
            code: PROVIDER_DISABLED.to_string(),
            missing: None,
            message: format!("{name}이(가) 꺼져 있어요. 설정에서 켤 수 있어요."),
        });
    }
    Ok(provider)
}

pub fn select_coding_worker(
    requested: Option<&str>,
    project_default: Option<&str>,
    settings: &Value,
) -> Result<SupportedProvider, FactoryWorkerRefusal> {
    let provider = select_enabled_provider(requested, project_default, settings)?;
    let name = provider.descriptor().display_name;
    if !provider.descriptor().capabilities.af_coding_delegation {
        return Err(FactoryWorkerRefusal {
            provider: Some(provider.id().to_string()),
            code: UNSUPPORTED_AF_CODING_PROVIDER.to_string(),
            missing: Some(ATTACHED_CAPABILITY.to_string()),
            message: format!(
                "{name}은(는) 코딩 작업자로 쓸 수 없어요. 없는 기능: 세션 붙이기. 다른 프로바이더를 골라 주세요."
            ),
        });
    }
    Ok(provider)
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
}
