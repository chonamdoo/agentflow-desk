use serde_json::{Map, Value};

const SLACK_LOGIN_CODES: &[&str] = &[
    "account_inactive",
    "invalid_auth",
    "not_authed",
    "token_expired",
    "token_revoked",
];
const SLACK_MAY_HAVE_SENT_CODES: &[&str] = &[
    "fatal_error",
    "internal_error",
    "request_timeout",
    "service_unavailable",
];
const MAX_CODE_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 200;
const MAX_WORD_CHARS: usize = 24;
const MAX_NUMBER_DIGITS: usize = 6;
const DESCRIPTION_PLACES: &[&str] = &["/description", "/error/message", "/message", "/detail"];
const MIN_SECRET_CHARS: usize = 4;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Rejection {
    pub message: String,
    pub code: String,
    pub nothing_was_sent: bool,
}

fn contains_secret(text: &str, secrets: &Map<String, Value>) -> bool {
    secrets
        .values()
        .filter_map(Value::as_str)
        .map(str::trim)
        .any(|secret| secret.len() >= MIN_SECRET_CHARS && text.contains(secret))
}

fn plain_code<'a>(raw: &'a Value, secrets: &Map<String, Value>) -> Option<&'a str> {
    raw.as_str().filter(|code| {
        !code.is_empty()
            && code.len() <= MAX_CODE_CHARS
            && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            && !contains_secret(code, secrets)
    })
}

fn is_plain_word(word: &str) -> bool {
    let word = word.trim_matches(|c: char| matches!(c, ':' | ',' | '.' | '\'' | '"' | '(' | ')'));
    word.len() <= MAX_WORD_CHARS
        && ((word.len() <= MAX_NUMBER_DIGITS && word.bytes().all(|b| b.is_ascii_digit()))
            || word
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || matches!(b, b'-' | b'_' | b'\'')))
}

pub(crate) fn plain_description<'a>(
    raw: &'a Value,
    secrets: &Map<String, Value>,
) -> Option<&'a str> {
    raw.as_str().map(str::trim).filter(|text| {
        !text.is_empty()
            && text.len() <= MAX_DESCRIPTION_CHARS
            && text.split(' ').all(is_plain_word)
            && !contains_secret(text, secrets)
    })
}

pub(crate) fn check(
    kind: &str,
    status: u16,
    body: &Value,
    secrets: &Map<String, Value>,
) -> Result<(), Rejection> {
    let http_ok = (200..300).contains(&status);
    let refused = matches!(kind, "slack" | "telegram") && body["ok"] == false;
    if http_ok && !refused {
        return Ok(());
    }
    let slack_code = (kind == "slack")
        .then(|| plain_code(&body["error"], secrets))
        .flatten();
    let detail = if kind == "slack" {
        slack_code
    } else {
        DESCRIPTION_PLACES
            .iter()
            .filter_map(|place| body.pointer(place))
            .find_map(|text| plain_description(text, secrets))
    };
    let login = status == 401 || slack_code.is_some_and(|code| SLACK_LOGIN_CODES.contains(&code));
    let head = match (http_ok, login) {
        (true, true) => format!("{kind} API rejected the login"),
        (true, false) => format!("{kind} API error"),
        (false, true) => format!("Upstream returned HTTP {status} and rejected the login"),
        (false, false) => format!("Upstream returned HTTP {status}"),
    };
    let message = match (detail, http_ok) {
        (Some(detail), _) => format!("{head}: {detail}"),
        (None, true) => format!("{head}: upstream_rejected"),
        (None, false) => head,
    };
    let answered = if http_ok {
        kind != "slack" || slack_code.is_some()
    } else {
        (400..500).contains(&status) && status != 408
    };
    Err(Rejection {
        message,
        code: slack_code.filter(|_| answered).map_or_else(
            || {
                if http_ok {
                    "upstream_rejected".to_string()
                } else {
                    format!("http_{status}")
                }
            },
            ToString::to_string,
        ),
        nothing_was_sent: answered
            && !slack_code.is_some_and(|code| SLACK_MAY_HAVE_SENT_CODES.contains(&code)),
    })
}

#[cfg(test)]
mod tests {
    use super::check;
    use serde_json::{Map, Value, json};

    fn secrets() -> Map<String, Value> {
        json!({ "botToken": "xoxb-secret-token-001", "signingSecret": "plain_secret_word" })
            .as_object()
            .cloned()
            .expect("secrets")
    }

    fn shown(kind: &str, status: u16, body: Value) -> (String, String, bool) {
        let rejection = check(kind, status, &body, &secrets()).expect_err("rejected");
        (
            af_redact::redact_sensitive_text(&rejection.message),
            rejection.code,
            rejection.nothing_was_sent,
        )
    }

    #[test]
    fn the_real_reason_is_shown_and_login_is_named_only_for_login_problems() {
        for (kind, status, body, message, code) in [
            (
                "slack",
                200,
                json!({ "ok": false, "error": "channel_not_found" }),
                "slack API error: channel_not_found",
                "channel_not_found",
            ),
            (
                "slack",
                200,
                json!({ "ok": false, "error": "invalid_auth" }),
                "slack API rejected the login: invalid_auth",
                "invalid_auth",
            ),
            (
                "slack",
                200,
                json!({ "ok": false, "error": "token_revoked" }),
                "slack API rejected the login: token_revoked",
                "token_revoked",
            ),
            (
                "telegram",
                400,
                json!({ "ok": false, "error_code": 400, "description": "Bad Request: chat not found" }),
                "Upstream returned HTTP 400: Bad Request: chat not found",
                "http_400",
            ),
            (
                "telegram",
                401,
                json!({ "ok": false, "error_code": 401, "description": "Unauthorized" }),
                "Upstream returned HTTP 401 and rejected the login: Unauthorized",
                "http_401",
            ),
            (
                "discord",
                403,
                json!({ "message": "Missing Access" }),
                "Upstream returned HTTP 403: Missing Access",
                "http_403",
            ),
            (
                "threads",
                400,
                json!({ "error": { "message": "Invalid parameter", "code": 100 } }),
                "Upstream returned HTTP 400: Invalid parameter",
                "http_400",
            ),
            (
                "unseen-messenger",
                422,
                json!({ "detail": "Text is too long" }),
                "Upstream returned HTTP 422: Text is too long",
                "http_422",
            ),
        ] {
            assert_eq!(
                shown(kind, status, body),
                (message.to_string(), code.to_string(), true)
            );
        }
        assert_eq!(
            check("slack", 200, &json!({ "ok": true }), &secrets()),
            Ok(())
        );
        assert_eq!(check("x", 201, &Value::Null, &secrets()), Ok(()));
    }

    #[test]
    fn text_that_may_hold_a_secret_is_never_shown() {
        for hidden in [
            "xoxb-secret-token-001",
            "plain_secret_word",
            "bad_plain_secret_word",
            "a1b2c3d4e5f6a7b8c9d0",
            "Invalid Token",
        ] {
            let (message, code, _) = shown("slack", 200, json!({ "ok": false, "error": hidden }));
            assert_eq!(message, "slack API error: upstream_rejected");
            assert_eq!(code, "upstream_rejected");
        }
        for hidden in [
            "Unauthorized: xoxb-secret-token-001",
            "Not Found: bot123456:AAExampleTokenValue",
            "see https://example.test/bot123",
            "see internal.example.test for details",
            "cannot reach someone@example.test",
            "cannot reach 821000001234",
        ] {
            let (message, _, _) = shown(
                "telegram",
                404,
                json!({ "ok": false, "description": hidden }),
            );
            assert_eq!(message, "Upstream returned HTTP 404");
        }
    }

    #[test]
    fn an_answer_that_leaves_doubt_is_not_called_unsent() {
        for (status, body) in [
            (500, json!({ "ok": false, "error": "upstream_boom" })),
            (408, Value::Null),
            (302, Value::Null),
            (200, json!({ "ok": false, "error": "internal_error" })),
            (200, json!({ "ok": false, "error": "fatal_error" })),
            (200, json!({ "ok": false })),
        ] {
            let (message, _, nothing_was_sent) = shown("slack", status, body);
            assert!(!nothing_was_sent, "{status}: {message}");
        }
    }
}
