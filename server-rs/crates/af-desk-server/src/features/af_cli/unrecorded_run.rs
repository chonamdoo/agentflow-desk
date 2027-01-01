use crate::providers::SupportedProvider;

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
    let code = match blocked {
        None | Some("backed_off" | "stalled") => {
            return format!("프로바이더 기록이 없는 작업이라 {name}이(가) 이어서 해요.");
        }
        Some(code) => code,
    };
    let reason = blocked_run_reason(name, code);
    format!("프로바이더 기록이 없는 작업을 {name}이(가) 이어 갈 수 없어요. {reason}")
}

pub fn blocked_run_reason(name: &str, code: &str) -> String {
    match code {
        "no_scope" => {
            "실행 범위가 없어요. 컴퓨터에서 af scope init을 실행한 뒤, 이 작업을 중단하고 다시 시도해 주세요."
                .to_string()
        }
        "needs_interactive_session" => {
            "자동 권한 설정이 없어요. 터미널에서 이어 가거나, 중단한 뒤 다시 시도해 주세요."
                .to_string()
        }
        "missing_worktree" => {
            "작업 폴더가 없어요. 이 작업을 중단한 뒤 다시 시도해 주세요.".to_string()
        }
        "other_host" => "다른 컴퓨터의 작업이에요. 그 컴퓨터에서 확인해 주세요.".to_string(),
        "no_host" => {
            "실행한 컴퓨터 기록이 없어요. 이 작업을 중단한 뒤 다시 시도해 주세요.".to_string()
        }
        "provider_not_locked" => {
            format!("{name} 실행 파일을 다시 등록해 주세요: af tools resolve")
        }
        _ => {
            format!("작업자를 붙이지 못했어요({code}). 이 작업을 중단한 뒤 다시 시도해 주세요.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNSEEN: &str = "provider-from-the-future";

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
            "missing_worktree",
            "other_host",
            "no_host",
            "code_from_the_future",
        ] {
            let text = unrecorded_run_notice(worker, Some(code));
            assert!(
                text.contains(name) && text.contains("이어 갈 수 없어요"),
                "{text}"
            );
            assert!(text.contains("주세요"), "{text}");
            assert_eq!(
                text.contains(code),
                code == "code_from_the_future",
                "{text}"
            );
        }
    }
}
