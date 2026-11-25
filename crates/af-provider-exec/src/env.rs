use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonValue};

const MAX_ENV_JSON_BYTES: usize = 4 * 1024 * 1024;

const SECRET_SUFFIXES: &[&str] = &[
    "_KEY",
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_CREDENTIAL",
    "_CREDENTIALS",
];

pub fn is_secret_env_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    SECRET_SUFFIXES.iter().any(|suffix| {
        let suffix_bytes = suffix.as_bytes();
        bytes.len() >= suffix_bytes.len()
            && bytes[bytes.len() - suffix_bytes.len()..].eq_ignore_ascii_case(suffix_bytes)
    })
}

pub fn should_keep_key(key: &str, allow: &BTreeSet<String>, strip: &BTreeSet<String>) -> bool {
    if strip.contains(key) {
        return false;
    }
    if is_secret_env_key(key) && !allow.contains(key) {
        return false;
    }
    true
}

pub fn sanitize_map(
    input: &BTreeMap<String, String>,
    allow: &BTreeSet<String>,
    strip: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let mut output = BTreeMap::new();
    for (key, value) in input {
        if !should_keep_key(key, allow, strip) {
            continue;
        }
        output.insert(key.clone(), value.clone());
    }
    output
}

pub fn sanitize_to_json_string(
    input: &BTreeMap<String, String>,
    allow: &BTreeSet<String>,
    strip: &BTreeSet<String>,
) -> String {
    let mut out = String::with_capacity(input.len() * 24 + 2);
    out.push('{');
    let mut first = true;
    for (key, value) in input {
        if !should_keep_key(key, allow, strip) {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        json::write_escaped_string(key, &mut out);
        out.push(':');
        json::write_escaped_string(value, &mut out);
    }
    out.push('}');
    out
}

pub fn parse_env_json(raw: &str) -> ExecResult<BTreeMap<String, String>> {
    let parsed = json::parse(raw)?;
    let entries = parsed
        .as_object()
        .ok_or_else(|| ExecError::new("invalid_env_json", "env input must be a json object", 2))?;
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        let string_value = value.as_str().ok_or_else(|| {
            ExecError::new(
                "invalid_env_json",
                format!("env value for '{key}' must be a string"),
                2,
            )
        })?;
        map.insert(key.clone(), string_value.to_string());
    }
    Ok(map)
}

pub fn read_bounded_utf8<R: Read>(mut reader: R) -> ExecResult<String> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let count = reader
            .read(&mut chunk)
            .map_err(|err| ExecError::io(format!("failed reading env json from stdin: {err}")))?;
        if count == 0 {
            break;
        }
        if bytes.len() + count > MAX_ENV_JSON_BYTES {
            return Err(ExecError::new(
                "input_too_large",
                format!("env json exceeds {MAX_ENV_JSON_BYTES} bytes"),
                2,
            ));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    String::from_utf8(bytes).map_err(|err| {
        ExecError::new(
            "invalid_utf8",
            format!("stdin is not valid utf-8: {err}"),
            2,
        )
    })
}

pub fn to_json_object(env_map: &BTreeMap<String, String>) -> JsonValue {
    let mut map = BTreeMap::new();
    for (key, value) in env_map {
        map.insert(key.clone(), JsonValue::string(value.clone()));
    }
    JsonValue::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_secret_suffixes_and_respects_allow_and_strip() {
        let mut input = BTreeMap::new();
        input.insert("PATH".to_string(), "/usr/bin".to_string());
        input.insert("HOME".to_string(), "/home/dev".to_string());
        input.insert("OPENAI_API_KEY".to_string(), "sk-1".to_string());
        input.insert("XAI_API_KEY".to_string(), "xai-1".to_string());
        input.insert("GH_TOKEN".to_string(), "ghp-1".to_string());
        input.insert("APP_SECRET".to_string(), "sec".to_string());
        input.insert("DB_PASSWORD".to_string(), "pw".to_string());
        input.insert("AWS_CREDENTIAL".to_string(), "cred".to_string());
        input.insert("CUSTOM_REMOVE".to_string(), "bye".to_string());

        let allow = BTreeSet::from(["XAI_API_KEY".to_string()]);
        let strip = BTreeSet::from(["CUSTOM_REMOVE".to_string(), "HOME".to_string()]);

        let sanitized = sanitize_map(&input, &allow, &strip);
        assert_eq!(sanitized.len(), 2);
        assert_eq!(sanitized.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(
            sanitized.get("XAI_API_KEY").map(String::as_str),
            Some("xai-1")
        );
    }

    #[test]
    fn strip_takes_precedence_over_allow() {
        let input = BTreeMap::from([("XAI_API_KEY".to_string(), "xai-1".to_string())]);
        let allow = BTreeSet::from(["XAI_API_KEY".to_string()]);
        let strip = BTreeSet::from(["XAI_API_KEY".to_string()]);

        let sanitized = sanitize_map(&input, &allow, &strip);
        assert!(sanitized.is_empty());
    }

    #[test]
    fn outputs_deterministic_sorted_json() {
        let input = parse_env_json(r#"{"Z_VAR":"2","A_VAR":"1","MY_TOKEN":"x"}"#).expect("valid");
        let sanitized = sanitize_map(&input, &BTreeSet::new(), &BTreeSet::new());
        assert_eq!(
            to_json_object(&sanitized).to_json_string(),
            r#"{"A_VAR":"1","Z_VAR":"2"}"#
        );
    }
}
