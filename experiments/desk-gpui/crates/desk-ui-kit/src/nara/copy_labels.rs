use super::NaraDisplayLang;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NaraAutonomyLevel {
    ReadOnly,
    Supervised,
    Auto,
    Full,
}

impl NaraAutonomyLevel {
    pub const ALL: [NaraAutonomyLevel; 4] =
        [Self::ReadOnly, Self::Supervised, Self::Auto, Self::Full];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Supervised => "supervised",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::ReadOnly => 0,
            Self::Supervised => 1,
            Self::Auto => 2,
            Self::Full => 3,
        }
    }

    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read_only" | "readonly" | "read-only" => Some(Self::ReadOnly),
            "supervised" | "ask" | "ask_first" => Some(Self::Supervised),
            "auto" | "workspace" => Some(Self::Auto),
            "full" | "full_access" | "autonomous" => Some(Self::Full),
            _ => None,
        }
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::ReadOnly, NaraDisplayLang::Ko) => "읽기 전용",
            (Self::ReadOnly, NaraDisplayLang::En) => "Read only",
            (Self::Supervised, NaraDisplayLang::Ko) => "먼저 묻기",
            (Self::Supervised, NaraDisplayLang::En) => "Ask first",
            (Self::Auto, NaraDisplayLang::Ko) => "자동",
            (Self::Auto, NaraDisplayLang::En) => "Auto",
            (Self::Full, NaraDisplayLang::Ko) => "전체 허용",
            (Self::Full, NaraDisplayLang::En) => "Full access",
        }
    }

    pub const fn hint(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::ReadOnly, NaraDisplayLang::Ko) => {
                "파일을 읽기만 해요. 고치거나 커밋하지 않아요."
            }
            (Self::ReadOnly, NaraDisplayLang::En) => "Reads files only. Does not edit or commit.",
            (Self::Supervised, NaraDisplayLang::Ko) => {
                "파일을 고치거나 명령을 실행하기 전에 물어봐요. 묻는 기능이 없는 프로바이더는 묻는 대신 파일을 고치지 않아요."
            }
            (Self::Supervised, NaraDisplayLang::En) => {
                "Asks before editing files or running commands. Providers without prompts skip edits instead."
            }
            (Self::Auto, NaraDisplayLang::Ko) => {
                "작업 공간 안에서 진행하고 위험한 작업만 승인을 요청해요."
            }
            (Self::Auto, NaraDisplayLang::En) => {
                "Works inside the workspace and asks only for risky actions."
            }
            (Self::Full, NaraDisplayLang::Ko) => "묻지 않고 모두 실행해요.",
            (Self::Full, NaraDisplayLang::En) => "Runs everything without asking.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NaraStalledReason {
    NoScope,
    Unsupported,
    NeedsPerson,
    ProviderNotLocked,
    BackedOff,
    Stalled,
    Other,
}

impl NaraStalledReason {
    pub fn parse_code_and_detail(raw: &str) -> Option<(Self, Option<&str>)> {
        let trimmed = desk_protocol::trim_ascii_whitespace(raw);
        if trimmed.is_empty() {
            return None;
        }
        let (token, detail) = if let Some(idx) = trimmed.find([':', '|']) {
            let head = desk_protocol::trim_ascii_whitespace(&trimmed[..idx]);
            let tail = desk_protocol::trim_ascii_whitespace(&trimmed[idx + 1..]);
            (head, (!tail.is_empty()).then_some(tail))
        } else {
            (
                desk_protocol::trim_ascii_whitespace(trimmed.trim_end_matches('.')),
                None,
            )
        };
        let kind = match token.to_ascii_lowercase().as_str() {
            "no_scope" | "no scope" | "unscoped" => Self::NoScope,
            "unsupported_provider" | "attach_unsupported" => Self::Unsupported,
            "needs_person" | "interactive_required" => Self::NeedsPerson,
            "provider_not_locked" | "not_locked" => Self::ProviderNotLocked,
            "backed_off" | "crash_loop" => Self::BackedOff,
            "attach_stalled" | "stalled" | "no_progress" => Self::Stalled,
            "attach_failed" => Self::Other,
            _ => return None,
        };
        Some((kind, detail))
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::NoScope, NaraDisplayLang::Ko) => "격리 설정 없음",
            (Self::NoScope, NaraDisplayLang::En) => "No scope",
            (Self::Unsupported, NaraDisplayLang::Ko) => "자동 연결 미지원",
            (Self::Unsupported, NaraDisplayLang::En) => "Unsupported",
            (Self::NeedsPerson, NaraDisplayLang::Ko) => "권한 확인 필요",
            (Self::NeedsPerson, NaraDisplayLang::En) => "Needs person",
            (Self::ProviderNotLocked, NaraDisplayLang::Ko) => "실행 파일 미확인",
            (Self::ProviderNotLocked, NaraDisplayLang::En) => "Provider missing",
            (Self::BackedOff, NaraDisplayLang::Ko) => "잠시 쉬는 중",
            (Self::BackedOff, NaraDisplayLang::En) => "Resting",
            (Self::Stalled, NaraDisplayLang::Ko) => "진행 없음",
            (Self::Stalled, NaraDisplayLang::En) => "No progress",
            (Self::Other, NaraDisplayLang::Ko) => "연결 멈춤",
            (Self::Other, NaraDisplayLang::En) => "Stopped",
        }
    }

    pub const fn reason(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::NoScope, NaraDisplayLang::Ko) => {
                "격리 설정 없이 시작한 작업이라 AI가 이어서 하지 못해요."
            }
            (Self::NoScope, NaraDisplayLang::En) => {
                "This task started without isolation scope, so AI cannot continue it."
            }
            (Self::Unsupported, NaraDisplayLang::Ko) => {
                "이 프로바이더는 작업을 자동으로 이어서 하지 못해요."
            }
            (Self::Unsupported, NaraDisplayLang::En) => {
                "This provider cannot continue tasks automatically."
            }
            (Self::NeedsPerson, NaraDisplayLang::Ko) => {
                "지금 권한으로는 AI가 혼자 이어서 하지 못해요."
            }
            (Self::NeedsPerson, NaraDisplayLang::En) => {
                "Current permissions do not allow AI to continue alone."
            }
            (Self::ProviderNotLocked, NaraDisplayLang::Ko) => {
                "이 프로바이더의 실행 파일을 확인하지 못해 시작하지 못했어요."
            }
            (Self::ProviderNotLocked, NaraDisplayLang::En) => {
                "Could not verify this provider executable to start the task."
            }
            (Self::BackedOff, NaraDisplayLang::Ko) => {
                "시작하자마자 꺼지는 일이 되풀이돼 잠시 쉬고 있어요."
            }
            (Self::BackedOff, NaraDisplayLang::En) => {
                "Repeated immediate exits occurred, so this task is resting briefly."
            }
            (Self::Stalled, NaraDisplayLang::Ko) => "진행이 없어서 멈췄어요.",
            (Self::Stalled, NaraDisplayLang::En) => "Stopped because no progress was made.",
            (Self::Other, NaraDisplayLang::Ko) => "붙이지 못함.",
            (Self::Other, NaraDisplayLang::En) => "Could not attach.",
        }
    }

    pub const fn next_step(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::NoScope, NaraDisplayLang::Ko) => {
                "다음에 할 일: 컴퓨터에서 af scope init을 실행한 뒤 작업을 새로 시작해 주세요."
            }
            (Self::NoScope, NaraDisplayLang::En) => {
                "Next step: run af scope init on your computer, then start a new task."
            }
            (Self::Unsupported, NaraDisplayLang::Ko) => {
                "다음에 할 일: 컴퓨터에서 직접 이어서 하거나 다른 프로바이더로 새로 시작해 주세요."
            }
            (Self::Unsupported, NaraDisplayLang::En) => {
                "Next step: continue on your computer or restart with another provider."
            }
            (Self::NeedsPerson, NaraDisplayLang::Ko) => {
                "다음에 할 일: 컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요."
            }
            (Self::NeedsPerson, NaraDisplayLang::En) => {
                "Next step: continue on your computer or check permissions for the project or bot."
            }
            (Self::ProviderNotLocked, NaraDisplayLang::Ko) => {
                "다음에 할 일: 컴퓨터에서 프로바이더가 설치돼 있는지 확인해 주세요."
            }
            (Self::ProviderNotLocked, NaraDisplayLang::En) => {
                "Next step: verify that the provider is installed on your computer."
            }
            (Self::BackedOff, NaraDisplayLang::Ko) => {
                "다음에 할 일: 기다리면 자동으로 다시 시도해요. 계속되면 컴퓨터에서 이 작업을 확인해 주세요."
            }
            (Self::BackedOff, NaraDisplayLang::En) => {
                "Next step: it will retry automatically. Check your computer if it continues."
            }
            (Self::Stalled, NaraDisplayLang::Ko) => {
                "다음에 할 일: 컴퓨터에서 작업을 확인한 뒤 다시 붙이기를 눌러 주세요."
            }
            (Self::Stalled, NaraDisplayLang::En) => {
                "Next step: check the task on your computer, then click Retry attach."
            }
            (Self::Other, NaraDisplayLang::Ko) => {
                "다음에 할 일: 컴퓨터에서 이 작업의 상태를 확인해 주세요."
            }
            (Self::Other, NaraDisplayLang::En) => {
                "Next step: check the status of this task on your computer."
            }
        }
    }
}

pub fn humanize_stalled_reason(raw: &str, lang: NaraDisplayLang) -> String {
    if let Some((kind, detail)) = NaraStalledReason::parse_code_and_detail(raw) {
        return match detail {
            Some(extra) => format!("{} ({extra}) {}", kind.reason(lang), kind.next_step(lang)),
            None => format!("{} {}", kind.reason(lang), kind.next_step(lang)),
        };
    }
    desk_protocol::trim_ascii_whitespace(raw).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NaraSentStatus {
    Queued,
    Sending,
    Sent,
    Read,
    Resolved,
    Failed,
    Unknown,
    Recalled,
}

impl NaraSentStatus {
    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Queued, NaraDisplayLang::Ko) => "보낼 예정",
            (Self::Queued, NaraDisplayLang::En) => "Queued",
            (Self::Sending, NaraDisplayLang::Ko) => "보내는 중",
            (Self::Sending, NaraDisplayLang::En) => "Sending",
            (Self::Sent, NaraDisplayLang::Ko) => "보냄",
            (Self::Sent, NaraDisplayLang::En) => "Sent",
            (Self::Read, NaraDisplayLang::Ko) => "읽음",
            (Self::Read, NaraDisplayLang::En) => "Read",
            (Self::Resolved, NaraDisplayLang::Ko) => "처리 완료",
            (Self::Resolved, NaraDisplayLang::En) => "Resolved",
            (Self::Failed, NaraDisplayLang::Ko) => "못 보냄",
            (Self::Failed, NaraDisplayLang::En) => "Failed",
            (Self::Unknown, NaraDisplayLang::Ko) => "결과 모름",
            (Self::Unknown, NaraDisplayLang::En) => "Unknown",
            (Self::Recalled, NaraDisplayLang::Ko) => "거둬들임",
            (Self::Recalled, NaraDisplayLang::En) => "Recalled",
        }
    }

    pub const fn allows_recall(self) -> bool {
        matches!(self, Self::Queued | Self::Sent)
    }

    pub const fn allows_resend(self) -> bool {
        matches!(self, Self::Failed)
    }

    pub const fn action_label(self, lang: NaraDisplayLang) -> Option<&'static str> {
        match (self, lang) {
            (Self::Queued, NaraDisplayLang::Ko) => Some("취소"),
            (Self::Queued, NaraDisplayLang::En) => Some("Cancel"),
            (Self::Sent, NaraDisplayLang::Ko) => Some("거둬들이기"),
            (Self::Sent, NaraDisplayLang::En) => Some("Recall"),
            (Self::Failed, NaraDisplayLang::Ko) => Some("다시 보내기"),
            (Self::Failed, NaraDisplayLang::En) => Some("Resend"),
            (Self::Unknown, NaraDisplayLang::Ko) => Some("먼저 확인"),
            (Self::Unknown, NaraDisplayLang::En) => Some("Verify first"),
            (Self::Sending | Self::Read | Self::Resolved | Self::Recalled, _) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NaraLimitResumeReason {
    SettingOff,
    ResetUnknown,
    AttemptsExhausted,
    Stopped,
    Expired,
    AccountChanged,
    PolicyDenied,
    NotifyOnly,
    Cancelled,
    Unknown,
}

impl NaraLimitResumeReason {
    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw.map(str::trim).unwrap_or_default() {
            "setting_off" => Self::SettingOff,
            "reset_unknown" => Self::ResetUnknown,
            "attempts_exhausted" => Self::AttemptsExhausted,
            "stopped" => Self::Stopped,
            "expired" => Self::Expired,
            "account_changed" => Self::AccountChanged,
            "policy_denied" => Self::PolicyDenied,
            "notify_only" => Self::NotifyOnly,
            "cancelled" => Self::Cancelled,
            _ => Self::Unknown,
        }
    }

    pub const fn message(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::SettingOff, NaraDisplayLang::Ko) => {
                "자동 이어 하기가 꺼져 있어요. 직접 다시 보내 주세요."
            }
            (Self::SettingOff, NaraDisplayLang::En) => {
                "Auto-continue is off. Send your message again yourself."
            }
            (Self::ResetUnknown, NaraDisplayLang::Ko) => {
                "언제 풀리는지 몰라서 이어 하지 않아요. 프로바이더의 계정 사용량 화면에서 직접 확인한 뒤 다시 보내 주세요."
            }
            (Self::ResetUnknown, NaraDisplayLang::En) => {
                "Reset time is unknown, so it won't auto-continue. Check your provider account usage directly, then send again."
            }
            (Self::AttemptsExhausted, NaraDisplayLang::Ko) => {
                "연속으로 한도에 닿아 이어 하지 않아요. 직접 다시 보내 주세요."
            }
            (Self::AttemptsExhausted, NaraDisplayLang::En) => {
                "Stopped auto-continuing after repeated limits. Send again yourself."
            }
            (Self::Stopped, NaraDisplayLang::Ko) => {
                "대화가 멈추거나 보관돼서 이어 하지 않아요. 직접 다시 보내 주세요."
            }
            (Self::Stopped, NaraDisplayLang::En) => {
                "Stopped or archived, so it won't auto-continue. Send again yourself."
            }
            (Self::Expired, NaraDisplayLang::Ko) => {
                "보낼 시각이 너무 지나 이어 하지 않아요. 직접 다시 보내 주세요."
            }
            (Self::Expired, NaraDisplayLang::En) => {
                "The resume time passed too long ago. Send again yourself."
            }
            (Self::AccountChanged, NaraDisplayLang::Ko) => {
                "계정이나 로그인, 모델이 바뀌어 이어 하지 않아요. 직접 다시 보내 주세요."
            }
            (Self::AccountChanged, NaraDisplayLang::En) => {
                "The account, sign-in, or model changed. Send again yourself."
            }
            (Self::PolicyDenied, NaraDisplayLang::Ko) => {
                "현재 권한이나 설정으로 이어 할 수 없어요. 직접 다시 보내 주세요."
            }
            (Self::PolicyDenied, NaraDisplayLang::En) => {
                "Current policy or settings block auto-continue. Send again yourself."
            }
            (Self::NotifyOnly, NaraDisplayLang::Ko) => {
                "한도 후 동작이 '알림만'으로 설정되어 자동으로 이어 하지 않아요. 직접 이어 갈 때까지 작업은 멈춰 있어요."
            }
            (Self::NotifyOnly, NaraDisplayLang::En) => {
                "Set to notify only, so it won't auto-continue. Work stays paused until you continue."
            }
            (Self::Cancelled, NaraDisplayLang::Ko) => {
                "이 대화의 이번 예약 1건을 취소했어요. 전역 한도 설정과 다른 대화의 예약은 바뀌지 않았어요."
            }
            (Self::Cancelled, NaraDisplayLang::En) => {
                "Cancelled this single reservation for this conversation. Your global limit setting and other conversations were not changed."
            }
            (Self::Unknown, NaraDisplayLang::Ko) => {
                "저절로 이어 하지 않아요. 직접 다시 보내 주세요."
            }
            (Self::Unknown, NaraDisplayLang::En) => {
                "Auto-continue is not scheduled. Send again yourself."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NaraSentItem {
    pub id: String,
    pub recipient: String,
    pub summary: String,
    pub sent_at: String,
    pub status: NaraSentStatus,
    pub blocked_reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autonomy_levels_match_four_canonical_tiers() {
        let labels: Vec<&str> = NaraAutonomyLevel::ALL
            .iter()
            .map(|level| level.label(NaraDisplayLang::Ko))
            .collect();
        assert_eq!(labels, vec!["읽기 전용", "먼저 묻기", "자동", "전체 허용"]);
        for level in NaraAutonomyLevel::ALL {
            assert_eq!(NaraAutonomyLevel::from_wire(level.slug()), Some(level));
            assert!(!level.hint(NaraDisplayLang::Ko).is_empty());
        }
    }

    #[test]
    fn stalled_reasons_map_opaque_codes_to_plain_korean() {
        let mapped = humanize_stalled_reason("attach_stalled", NaraDisplayLang::Ko);
        assert!(mapped.contains("진행이 없어서 멈췄어요."));
        assert!(!mapped.contains("attach_stalled"));
        let with_detail = humanize_stalled_reason(
            "attach_stalled: provider process exited 137",
            NaraDisplayLang::Ko,
        );
        assert!(with_detail.contains("진행이 없어서 멈췄어요."));
        assert!(with_detail.contains("provider process exited 137"));
        assert!(!with_detail.contains("attach_stalled"));
        let mixed_pipe = humanize_stalled_reason("attach_stalled|HTTP: 503", NaraDisplayLang::Ko);
        assert!(mixed_pipe.contains("진행이 없어서 멈췄어요."));
        assert!(mixed_pipe.contains("HTTP: 503"));
        assert!(!mixed_pipe.contains("attach_stalled"));
        let mixed_colon = humanize_stalled_reason("attach_stalled: a|b", NaraDisplayLang::Ko);
        assert!(mixed_colon.contains("진행이 없어서 멈췄어요."));
        assert!(mixed_colon.contains("a|b"));
        let backoff = humanize_stalled_reason("backed_off", NaraDisplayLang::Ko);
        assert!(backoff.contains("잠시 쉬고 있어요."));
        let needs = humanize_stalled_reason("needs_person", NaraDisplayLang::Ko);
        assert!(needs.contains("지금 권한으로는"));
        assert_eq!(
            humanize_stalled_reason("HTTP request stalled after 30s", NaraDisplayLang::Ko),
            "HTTP request stalled after 30s"
        );
        assert_eq!(
            humanize_stalled_reason("retrying with exponential backoff", NaraDisplayLang::Ko),
            "retrying with exponential backoff"
        );
        assert_eq!(
            humanize_stalled_reason("사용자 지정 안내", NaraDisplayLang::Ko),
            "사용자 지정 안내"
        );
    }

    #[test]
    fn sent_status_never_offers_resend_for_unknown_delivery() {
        assert!(!NaraSentStatus::Unknown.allows_resend());
        assert_eq!(
            NaraSentStatus::Unknown.action_label(NaraDisplayLang::Ko),
            Some("먼저 확인")
        );
        assert!(NaraSentStatus::Failed.allows_resend());
        assert!(NaraSentStatus::Sent.allows_recall());
        assert_eq!(
            NaraSentStatus::Recalled.action_label(NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            NaraSentStatus::Resolved.label(NaraDisplayLang::Ko),
            "처리 완료"
        );
        assert!(!NaraSentStatus::Resolved.allows_recall());
        assert!(!NaraSentStatus::Resolved.allows_resend());
        assert_eq!(
            NaraSentStatus::Resolved.action_label(NaraDisplayLang::Ko),
            None
        );
    }

    #[test]
    fn limit_resume_reasons_cover_contract_values_and_fail_closed() {
        let cases = [
            ("setting_off", NaraLimitResumeReason::SettingOff),
            ("reset_unknown", NaraLimitResumeReason::ResetUnknown),
            (
                "attempts_exhausted",
                NaraLimitResumeReason::AttemptsExhausted,
            ),
            ("stopped", NaraLimitResumeReason::Stopped),
            ("expired", NaraLimitResumeReason::Expired),
            ("account_changed", NaraLimitResumeReason::AccountChanged),
            ("policy_denied", NaraLimitResumeReason::PolicyDenied),
            ("notify_only", NaraLimitResumeReason::NotifyOnly),
            ("cancelled", NaraLimitResumeReason::Cancelled),
            ("future_reason", NaraLimitResumeReason::Unknown),
        ];
        for (raw, expected) in cases {
            assert_eq!(NaraLimitResumeReason::from_wire(Some(raw)), expected);
            assert!(!expected.message(NaraDisplayLang::Ko).is_empty());
            assert!(!expected.message(NaraDisplayLang::En).is_empty());
        }
        assert_eq!(
            NaraLimitResumeReason::from_wire(None),
            NaraLimitResumeReason::Unknown
        );
    }
}
