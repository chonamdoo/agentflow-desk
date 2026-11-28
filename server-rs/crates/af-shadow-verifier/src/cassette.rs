use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::diff::redact::{redact_json_path_for_display, redact_sensitive_text, redacted_marker};

pub const REDACTED_VALUE: &str = "[REDACTED]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolatileFieldRule {
    NumberNonNegative,
    NonEmptyString,
    IsoTimestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedHttpCase {
    pub id: String,
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub auth: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub volatile: BTreeMap<String, VolatileFieldRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedWsCase {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub auth: Option<String>,
    #[serde(default)]
    pub send_frames: Vec<String>,
    #[serde(default)]
    pub expected_frames: Option<usize>,
    #[serde(default)]
    pub volatile: BTreeMap<String, VolatileFieldRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CassetteCase {
    Http(RecordedHttpCase),
    Ws(RecordedWsCase),
}

#[derive(Debug, Deserialize)]
struct RawCassetteLine {
    #[serde(default)]
    kind: Option<String>,
    id: String,
    #[serde(default)]
    method: Option<String>,
    path: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    auth: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    send_frames: Option<Vec<String>>,
    #[serde(default)]
    expected_frames: Option<usize>,
    #[serde(default)]
    volatile: BTreeMap<String, VolatileFieldRule>,
}

#[derive(Debug, Error)]
pub enum CassetteError {
    #[error("failed to read cassette {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid cassette JSONL at line {line}: {message}")]
    Parse { line: usize, message: String },
    #[error("invalid auth mode {auth:?} in case {case_id}")]
    InvalidAuth { case_id: String, auth: String },
    #[error("cassette contains zero cases")]
    Empty,
    #[error("forbidden volatile rule on {path} in case {case_id}")]
    ForbiddenVolatilePath { case_id: String, path: String },
}

pub fn is_sensitive_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("set-cookie")
        || name.eq_ignore_ascii_case("x-api-key")
        || name.eq_ignore_ascii_case("proxy-authorization")
        || name.eq_ignore_ascii_case("x-channel-token")
        || name.eq_ignore_ascii_case("x-telegram-bot-api-secret-token")
}

pub fn is_forbidden_volatile_path(path: &str) -> bool {
    path.split(['.', '[', ']'])
        .map(|seg| seg.trim_matches('"'))
        .any(|seg| {
            !seg.is_empty()
                && seg != "$"
                && seg != "*"
                && !seg.bytes().all(|b| b.is_ascii_digit())
                && (seg.eq_ignore_ascii_case("error")
                    || seg.to_ascii_lowercase().starts_with("error"))
        })
}

pub fn redact_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut redacted = BTreeMap::new();
    for (key, value) in headers {
        let masked = if is_sensitive_header(key) {
            REDACTED_VALUE.to_string()
        } else {
            value.clone()
        };
        redacted.insert(key.clone(), masked);
    }
    redacted
}

impl RecordedHttpCase {
    pub fn redacted(&self) -> Self {
        Self {
            id: self.id.clone(),
            method: self.method.clone(),
            path: self.path.clone(),
            headers: redact_headers(&self.headers),
            auth: self.auth.clone(),
            body: self.body.clone(),
            volatile: self.volatile.clone(),
        }
    }
}

fn validate_auth(case_id: &str, auth: Option<&str>) -> Result<(), CassetteError> {
    match auth {
        None | Some("none") | Some("bearer") => Ok(()),
        Some(other) => Err(CassetteError::InvalidAuth {
            case_id: redact_sensitive_text(case_id),
            auth: redacted_marker(other),
        }),
    }
}

fn validate_volatile_rules(
    case_id: &str,
    volatile: &BTreeMap<String, VolatileFieldRule>,
) -> Result<(), CassetteError> {
    for path in volatile.keys() {
        if is_forbidden_volatile_path(path) {
            return Err(CassetteError::ForbiddenVolatilePath {
                case_id: redact_sensitive_text(case_id),
                path: redact_json_path_for_display(path),
            });
        }
    }
    Ok(())
}

fn parse_raw_case(line_num: usize, raw: RawCassetteLine) -> Result<CassetteCase, CassetteError> {
    let is_ws = match raw.kind.as_deref() {
        Some("http") => {
            if raw.send_frames.is_some() {
                return Err(CassetteError::Parse {
                    line: line_num,
                    message: "http case must not specify send_frames".to_string(),
                });
            }
            false
        }
        Some("ws") => {
            if raw.method.is_some() {
                return Err(CassetteError::Parse {
                    line: line_num,
                    message: "ws case must not specify method".to_string(),
                });
            }
            true
        }
        Some(_) => {
            return Err(CassetteError::Parse {
                line: line_num,
                message: "unknown cassette kind".to_string(),
            });
        }
        None => match (raw.method.is_some(), raw.send_frames.is_some()) {
            (true, false) => false,
            (false, true) => true,
            (true, true) => {
                return Err(CassetteError::Parse {
                    line: line_num,
                    message: "ambiguous cassette line has both method and send_frames".to_string(),
                });
            }
            (false, false) => {
                return Err(CassetteError::Parse {
                    line: line_num,
                    message: "ambiguous cassette line missing kind, method, and send_frames"
                        .to_string(),
                });
            }
        },
    };

    validate_auth(&raw.id, raw.auth.as_deref())?;
    validate_volatile_rules(&raw.id, &raw.volatile)?;

    if is_ws {
        Ok(CassetteCase::Ws(RecordedWsCase {
            id: raw.id,
            path: raw.path,
            headers: raw.headers,
            auth: raw.auth,
            send_frames: raw.send_frames.unwrap_or_default(),
            expected_frames: raw.expected_frames,
            volatile: raw.volatile,
        }))
    } else {
        let method = raw.method.ok_or_else(|| CassetteError::Parse {
            line: line_num,
            message: "http case requires method".to_string(),
        })?;
        if method.trim().is_empty() {
            return Err(CassetteError::Parse {
                line: line_num,
                message: "http case method must not be empty".to_string(),
            });
        }
        Ok(CassetteCase::Http(RecordedHttpCase {
            id: raw.id,
            method,
            path: raw.path,
            headers: raw.headers,
            auth: raw.auth,
            body: raw.body,
            volatile: raw.volatile,
        }))
    }
}

pub fn parse_cassette_jsonl(input: &str) -> Result<Vec<CassetteCase>, CassetteError> {
    let mut cases = Vec::new();
    for (idx, raw_line) in input.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_num = idx + 1;
        let raw: RawCassetteLine =
            serde_json::from_str(trimmed).map_err(|err| CassetteError::Parse {
                line: line_num,
                message: redact_sensitive_text(&err.to_string()),
            })?;
        cases.push(parse_raw_case(line_num, raw)?);
    }
    if cases.is_empty() {
        return Err(CassetteError::Empty);
    }
    Ok(cases)
}

pub fn load_cassette(path: &Path) -> Result<Vec<CassetteCase>, CassetteError> {
    let content = fs::read_to_string(path).map_err(|source| CassetteError::Io {
        path: path.display().to_string(),
        source,
    })?;
    parse_cassette_jsonl(&content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_headers_strips_sensitive_keys_case_insensitively() {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), "Bearer top-secret".to_string());
        headers.insert("COOKIE".to_string(), "session=xyz".to_string());
        headers.insert("Set-Cookie".to_string(), "codeden_token_1=abc".to_string());
        headers.insert("X-Api-Key".to_string(), "ak_live_123".to_string());
        headers.insert(
            "Proxy-Authorization".to_string(),
            "Basic dXNlcjpwYXNz".to_string(),
        );
        headers.insert("Content-Type".to_string(), "application/json".to_string());

        let redacted = redact_headers(&headers);
        assert_eq!(
            redacted.get("Authorization").map(String::as_str),
            Some(REDACTED_VALUE)
        );
        assert_eq!(
            redacted.get("COOKIE").map(String::as_str),
            Some(REDACTED_VALUE)
        );
        assert_eq!(
            redacted.get("Set-Cookie").map(String::as_str),
            Some(REDACTED_VALUE)
        );
        assert_eq!(
            redacted.get("X-Api-Key").map(String::as_str),
            Some(REDACTED_VALUE)
        );
        assert_eq!(
            redacted.get("Proxy-Authorization").map(String::as_str),
            Some(REDACTED_VALUE)
        );
        assert_eq!(
            redacted.get("Content-Type").map(String::as_str),
            Some("application/json")
        );
    }

    #[test]
    fn parses_mixed_http_and_ws_jsonl_cassette() {
        let jsonl = r#"
{"id":"health-public","method":"GET","path":"/api/health","auth":"none","body":null,"volatile":{"$.uptimeSec":"number_non_negative","$.instanceId":"non_empty_string"}}
{"id":"ws-events","path":"/ws","auth":"bearer","send_frames":["{\"type\":\"ping\"}"],"volatile":{"$.ts":"iso_timestamp"}}
{"kind":"ws","id":"ws-explicit","path":"/ws","auth":"none"}
"#;
        let cases = parse_cassette_jsonl(jsonl).expect("cassette parses");
        assert_eq!(cases.len(), 3);
        assert!(matches!(&cases[0], CassetteCase::Http(c) if c.id == "health-public"));
        assert!(matches!(&cases[1], CassetteCase::Ws(c) if c.id == "ws-events"));
        assert!(matches!(&cases[2], CassetteCase::Ws(c) if c.id == "ws-explicit"));
    }

    #[test]
    fn rejects_ambiguous_lines_missing_method_and_send_frames() {
        let jsonl = r#"{"id":"broken-http","path":"/api/health","auth":"none"}"#;
        let err = parse_cassette_jsonl(jsonl).unwrap_err();
        assert!(matches!(err, CassetteError::Parse { .. }));
    }

    #[test]
    fn rejects_unknown_auth_mode_and_empty_cassette() {
        let jsonl = r#"{"id":"bad","method":"GET","path":"/api/health","auth":"basic"}"#;
        assert!(matches!(
            parse_cassette_jsonl(jsonl).unwrap_err(),
            CassetteError::InvalidAuth { .. }
        ));
        assert!(matches!(
            parse_cassette_jsonl("\n   \n").unwrap_err(),
            CassetteError::Empty
        ));
    }

    #[test]
    fn rejects_volatile_rules_on_http_and_ws_error_fields() {
        for path in [
            "$.error",
            "$.error.code",
            "$.error.message",
            "$[0].error",
            "$[*].error.code",
        ] {
            let jsonl = format!(
                r#"{{"id":"err-case","method":"GET","path":"/api/host/status","volatile":{{"{path}":"non_empty_string"}}}}"#
            );
            let err = parse_cassette_jsonl(&jsonl).unwrap_err();
            assert!(
                matches!(err, CassetteError::ForbiddenVolatilePath { .. }),
                "expected rejection for {path}"
            );
        }

        let secret_paths = [
            (
                r#"$.error["https://x?token=CASSETTE_S3CRET"].ts"#,
                "CASSETTE_S3CRET",
                true,
            ),
            (
                r#"$.error["https://x?key=CASSETTE_S3CRET"].ts"#,
                "CASSETTE_S3CRET",
                true,
            ),
            ("$.error.token.CHILD_S3CRET", "CHILD_S3CRET", false),
            ("$.error[token].CHILD_S3CRET", "CHILD_S3CRET", false),
        ];
        for (path, secret, expect_trailing_ts) in secret_paths {
            let escaped = serde_json::to_string(path).unwrap();
            let jsonl = format!(
                r#"{{"id":"err-secret","method":"GET","path":"/api/host/status","volatile":{{{escaped}:"non_empty_string"}}}}"#
            );
            let err = parse_cassette_jsonl(&jsonl).unwrap_err();
            let rendered = err.to_string();
            assert!(!rendered.contains(secret), "leaked {secret} in {rendered}");
            assert!(
                rendered.contains("[REDACTED sha256:"),
                "missing redaction in {rendered}"
            );
            if expect_trailing_ts {
                assert!(rendered.contains("].ts"), "missing .ts in {rendered}");
            }
        }
    }

    #[test]
    fn errors_never_expose_raw_untrusted_kind_or_auth_values() {
        let kind_jsonl = r#"{"kind":"https://alice:s3cret_pw@example.com/ws","id":"k1","method":"GET","path":"/api/health"}"#;
        let kind_err = parse_cassette_jsonl(kind_jsonl).unwrap_err();
        let kind_disp = kind_err.to_string();
        let kind_dbg = format!("{kind_err:?}");
        for text in [&kind_disp, &kind_dbg] {
            assert!(!text.contains("alice"), "leaked user in {text}");
            assert!(!text.contains("s3cret_pw"), "leaked password in {text}");
        }

        let auth_jsonl = r#"{"id":"https://bob:pw2@example.com/id","method":"GET","path":"/api/health","auth":"https://alice:s3cret_pw@example.com/auth"}"#;
        let auth_err = parse_cassette_jsonl(auth_jsonl).unwrap_err();
        let auth_disp = auth_err.to_string();
        let auth_dbg = format!("{auth_err:?}");
        for text in [&auth_disp, &auth_dbg] {
            assert!(!text.contains("alice"), "leaked auth user in {text}");
            assert!(!text.contains("s3cret_pw"), "leaked auth pw in {text}");
            assert!(!text.contains("bob"), "leaked case id user in {text}");
            assert!(!text.contains("pw2"), "leaked case id pw in {text}");
        }
    }
}
