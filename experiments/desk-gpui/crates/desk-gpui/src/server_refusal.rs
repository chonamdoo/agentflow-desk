use desk_protocol::DeskError;
use serde_json::Value;

const OWN_WORDS: [&str; 4] = [
    "direct_api_owner_only_chat_required",
    "subscription_owner_only_required",
    "estop_active",
    "host_boot_hold",
];

fn said(err: &DeskError) -> Option<String> {
    let DeskError::HttpStatus { message, .. } = err else {
        return None;
    };
    let body: Value = serde_json::from_str(message).ok()?;
    let text = body.pointer("/error/message")?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn server_text(err: &DeskError) -> String {
    said(err).unwrap_or_else(|| err.to_string())
}

pub(crate) fn connector_save_text(err: &DeskError) -> String {
    let own = matches!(
        err,
        DeskError::HttpStatus { message, .. }
            if OWN_WORDS.iter().any(|code| message.to_ascii_lowercase().contains(code))
    );
    said(err)
        .filter(|_| !own)
        .unwrap_or_else(|| crate::backend::format_bot_channel_binding_error_ko(err))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(message: &str) -> DeskError {
        DeskError::HttpStatus {
            status: 500,
            message: message.to_owned(),
        }
    }

    #[test]
    fn a_refusal_shows_the_words_the_server_sent() {
        let body = r#"{"error":{"code":"vault_write_failed","message":"열쇠 보관함을 풀고 다시 저장해 주세요"}}"#;
        for text in [
            server_text(&refusal(body)),
            connector_save_text(&refusal(body)),
        ] {
            assert_eq!(text, "열쇠 보관함을 풀고 다시 저장해 주세요");
        }
    }

    #[test]
    fn a_refusal_without_words_keeps_the_old_message() {
        for body in ["not json", r#"{"error":{"code":"x","message":"  "}}"#] {
            assert_eq!(server_text(&refusal(body)), refusal(body).to_string());
            assert_eq!(
                connector_save_text(&refusal(body)),
                "채널 연결을 저장하지 못했습니다 (HTTP 500)."
            );
        }
    }

    #[test]
    fn known_refusals_keep_the_app_s_own_korean() {
        let body = r#"{"error":{"code":"estop_active","message":"estop is active"}}"#;
        assert_eq!(
            connector_save_text(&refusal(body)),
            "전체 정지 상태에서는 채널 연결을 변경할 수 없습니다."
        );
    }
}
