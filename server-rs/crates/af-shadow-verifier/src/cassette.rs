use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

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
}

pub fn is_forbidden_volatile_path(path: &str) -> bool {
    path == "$.error"
        || path == "$.error.code"
        || path == "$.error.message"
        || path.starts_with("$.error.")
        || path.starts_with("$.error[")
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
            case_id: case_id.to_string(),
            auth: other.to_string(),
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
                case_id: case_id.to_string(),
                path: path.clone(),
            });
        }
    }
    Ok(())
}

pub fn parse_cassette_jsonl(input: &str) -> Result<Vec<CassetteCase>, CassetteError> {
    let mut cases = Vec::new();
    for (idx, raw_line) in input.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_num = idx + 1;
        let case: CassetteCase =
            serde_json::from_str(trimmed).map_err(|err| CassetteError::Parse {
                line: line_num,
                message: err.to_string(),
            })?;
        match &case {
            CassetteCase::Http(http_case) => {
                if http_case.method.trim().is_empty() {
                    return Err(CassetteError::Parse {
                        line: line_num,
                        message: "http case method must not be empty".to_string(),
                    });
                }
                validate_auth(&http_case.id, http_case.auth.as_deref())?;
                validate_volatile_rules(&http_case.id, &http_case.volatile)?;
            }
            CassetteCase::Ws(ws_case) => {
                validate_auth(&ws_case.id, ws_case.auth.as_deref())?;
                validate_volatile_rules(&ws_case.id, &ws_case.volatile)?;
            }
        }
        cases.push(case);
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
"#;
        let cases = parse_cassette_jsonl(jsonl).expect("cassette parses");
        assert_eq!(cases.len(), 2);
        match &cases[0] {
            CassetteCase::Http(c) => {
                assert_eq!(c.id, "health-public");
                assert_eq!(c.method, "GET");
                assert!(c.headers.is_empty());
                assert_eq!(
                    c.volatile.get("$.uptimeSec"),
                    Some(&VolatileFieldRule::NumberNonNegative)
                );
            }
            CassetteCase::Ws(_) => panic!("expected http case"),
        }
        match &cases[1] {
            CassetteCase::Ws(c) => {
                assert_eq!(c.id, "ws-events");
                assert_eq!(c.send_frames.len(), 1);
                assert_eq!(
                    c.volatile.get("$.ts"),
                    Some(&VolatileFieldRule::IsoTimestamp)
                );
            }
            CassetteCase::Http(_) => panic!("expected ws case"),
        }
    }

    #[test]
    fn rejects_unknown_auth_mode() {
        let jsonl = r#"{"id":"bad","method":"GET","path":"/api/health","auth":"basic"}"#;
        let err = parse_cassette_jsonl(jsonl).unwrap_err();
        assert!(matches!(err, CassetteError::InvalidAuth { .. }));
    }

    #[test]
    fn rejects_empty_cassette() {
        let err = parse_cassette_jsonl("\n   \n").unwrap_err();
        assert!(matches!(err, CassetteError::Empty));
    }

    #[test]
    fn rejects_volatile_rules_on_error_fields() {
        for path in ["$.error", "$.error.code", "$.error.message"] {
            let jsonl = format!(
                r#"{{"id":"err-case","method":"GET","path":"/api/host/status","volatile":{{"{path}":"non_empty_string"}}}}"#
            );
            let err = parse_cassette_jsonl(&jsonl).unwrap_err();
            assert!(matches!(err, CassetteError::ForbiddenVolatilePath { .. }));
        }
    }
}
