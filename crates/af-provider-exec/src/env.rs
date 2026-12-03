use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonValue};

const MAX_ENV_JSON_BYTES: usize = 4 * 1024 * 1024;

const BLOCKED_EXACT: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "DBUS_SESSION_BUS_ADDRESS",
    "AF_HUMAN_SURFACE",
    "AF_HOST_SESSION",
    "AF_CGROUP_ROOT",
];

const SECRET_SUFFIXES: &[&[u8]] = &[
    b"_KEY",
    b"_SECRET",
    b"_TOKEN",
    b"_PASSWORD",
    b"_PASS",
    b"_CREDENTIAL",
    b"_CREDENTIALS",
    b"_AUTH",
];

const ALLOWED_IDENT_PREFIXES: &[&[u8]] = &[b"LC_", b"XDG_", b"AGENT_FLOW_"];

pub fn is_valid_env_key(key: &str) -> bool {
    !key.is_empty() && !key.contains('=') && !key.contains('\0')
}

pub fn is_valid_env_value(value: &str) -> bool {
    !value.contains('\0')
}

pub fn is_valid_env_kv(key: &str, value: &str) -> bool {
    is_valid_env_key(key) && is_valid_env_value(value)
}

fn starts_with_ci(key: &str, prefix: &[u8]) -> bool {
    let bytes = key.as_bytes();
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn matches_ident_prefix(key: &str, prefix: &[u8]) -> bool {
    let bytes = key.as_bytes();
    bytes.len() > prefix.len()
        && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
        && bytes[prefix.len()..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

pub fn is_secret_env_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    let Some(&last) = bytes.last() else {
        return false;
    };
    if !matches!(
        last.to_ascii_uppercase(),
        b'Y' | b'T' | b'N' | b'D' | b'S' | b'L' | b'H'
    ) {
        return false;
    }
    SECRET_SUFFIXES.iter().any(|suffix| {
        bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    })
}

fn matches_any_ci(candidates: &[&str], key: &str) -> bool {
    candidates.iter().any(|c| c.eq_ignore_ascii_case(key))
}

fn is_allowed_exact_ci(key: &str) -> bool {
    let candidates: &[&str] = match key.len() {
        2 => &["CI", "OS", "TZ"],
        3 => &["PWD", "TMP"],
        4 => &["HOME", "LANG", "PATH", "TEMP", "TERM", "USER"],
        5 => &["PAGER", "SHELL", "SHLVL"],
        6 => &["AF_RUN", "EDITOR", "OLDPWD", "TMPDIR", "VISUAL", "WINDIR"],
        7 => &["APPDATA", "COMSPEC", "DISPLAY", "LOGNAME", "PATHEXT"],
        8 => &[
            "AGY_HOME", "CLICOLOR", "HOMEPATH", "LANGUAGE", "NODE_ENV", "NO_COLOR", "USERNAME",
        ],
        9 => &["AF_RUN_ID", "COLORTERM", "HOMEDRIVE", "PNPM_HOME"],
        10 => &["AF_CARD_ID", "CODEX_HOME", "SYSTEMROOT", "VOLTA_HOME"],
        11 => &[
            "BUN_INSTALL",
            "FORCE_COLOR",
            "PROGRAMDATA",
            "SYSTEMDRIVE",
            "USERPROFILE",
        ],
        12 => &[
            "LOCALAPPDATA",
            "PROGRAMFILES",
            "SSL_CERT_DIR",
            "TERM_PROGRAM",
        ],
        13 => &["AF_SCOPE_LEAF", "GH_CONFIG_DIR", "SSL_CERT_FILE"],
        14 => &["CLICOLOR_FORCE"],
        15 => &["GEMINI_CLI_HOME", "OPENCODE_CONFIG", "WAYLAND_DISPLAY"],
        17 => &[
            "CLAUDE_CONFIG_DIR",
            "CURSOR_CONFIG_DIR",
            "PROGRAMFILES(X86)",
        ],
        18 => &["COMMONPROGRAMFILES"],
        19 => &["NODE_EXTRA_CA_CERTS", "OPENCODE_CONFIG_DIR"],
        20 => &[
            "GOOGLE_CLOUD_PROJECT",
            "NUMBER_OF_PROCESSORS",
            "TERM_PROGRAM_VERSION",
        ],
        21 => &["AGENT_FLOW_STATE_ROOT", "GOOGLE_CLOUD_LOCATION"],
        22 => &[
            "CLAUDE_CODE_USE_VERTEX",
            "GOOGLE_GEMINI_BASE_URL",
            "PROCESSOR_ARCHITECTURE",
        ],
        23 => &[
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_FOUNDRY",
            "COMMONPROGRAMFILES(X86)",
            "OPENCODE_CONFIG_CONTENT",
        ],
        _ => return false,
    };
    matches_any_ci(candidates, key)
}

fn contains_ci_slice(list: &[String], key: &str) -> bool {
    !list.is_empty() && list.iter().any(|item| item.eq_ignore_ascii_case(key))
}

fn is_allowed_ci_slices(key: &str, allow: &[String], strip: &[String]) -> bool {
    if !is_valid_env_key(key) {
        return false;
    }
    if contains_ci_slice(strip, key) {
        return false;
    }
    let first = key.as_bytes()[0].to_ascii_uppercase();
    if matches!(first, b'A' | b'C' | b'D' | b'E')
        && (starts_with_ci(key, b"CODEDEN_")
            || starts_with_ci(key, b"AF_TEST_")
            || BLOCKED_EXACT.iter().any(|b| b.eq_ignore_ascii_case(key)))
    {
        return false;
    }
    if contains_ci_slice(allow, key) {
        return true;
    }
    if is_secret_env_key(key) {
        return false;
    }
    if matches!(first, b'L' | b'X' | b'A')
        && ALLOWED_IDENT_PREFIXES
            .iter()
            .any(|prefix| matches_ident_prefix(key, prefix))
    {
        return true;
    }
    is_allowed_exact_ci(key)
}

pub fn sanitize_json_str_into(
    raw: &str,
    allow: &[String],
    strip: &[String],
    out: &mut String,
) -> ExecResult<()> {
    let parsed = json::parse_borrowed(raw)?;
    let entries = parsed
        .as_object()
        .ok_or_else(|| ExecError::new("invalid_env_json", "env input must be a json object", 2))?;
    let mut pairs: Vec<(&str, &str, usize)> = Vec::with_capacity(entries.len());
    for (idx, (key, value)) in entries.iter().enumerate() {
        let key_str = key.as_ref();
        if !is_valid_env_key(key_str) {
            return Err(ExecError::new(
                "invalid_env_json",
                error::concat_parts(&[
                    "invalid env key '",
                    key_str,
                    "': must be non-empty without '=' or NUL",
                ]),
                2,
            ));
        }
        let string_value = value.as_str().ok_or_else(|| {
            ExecError::new(
                "invalid_env_json",
                error::concat_parts(&["env value for '", key_str, "' must be a string"]),
                2,
            )
        })?;
        if !is_valid_env_value(string_value) {
            return Err(ExecError::new(
                "invalid_env_json",
                error::concat_parts(&["env value for '", key_str, "' must not contain NUL"]),
                2,
            ));
        }
        pairs.push((key_str, string_value, idx));
    }
    json::sort_by(&mut pairs, |a, b| a.0.cmp(b.0).then_with(|| a.2.cmp(&b.2)));
    out.push('{');
    let mut first = true;
    for pos in 0..pairs.len() {
        let (key, value, _) = pairs[pos];
        if pos + 1 < pairs.len() && pairs[pos + 1].0 == key {
            continue;
        }
        if !is_allowed_ci_slices(key, allow, strip) {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        json::write_escaped_string(key, out);
        out.push(':');
        json::write_escaped_string(value, out);
    }
    out.push('}');
    Ok(())
}

pub fn sanitize_os_env_into(allow: &[String], strip: &[String], out: &mut String) {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (raw_key, raw_value) in std::env::vars_os() {
        let (Ok(key), Ok(value)) = (raw_key.into_string(), raw_value.into_string()) else {
            continue;
        };
        if is_valid_env_kv(&key, &value) && is_allowed_ci_slices(&key, allow, strip) {
            pairs.push((key, value));
        }
    }
    json::sort_by(&mut pairs, |a, b| a.0.cmp(&b.0));
    out.push('{');
    let mut first = true;
    for pos in 0..pairs.len() {
        if pos + 1 < pairs.len() && pairs[pos + 1].0 == pairs[pos].0 {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        json::write_escaped_string(&pairs[pos].0, out);
        out.push(':');
        json::write_escaped_string(&pairs[pos].1, out);
    }
    out.push('}');
}

fn contains_ci(set: &BTreeSet<String>, key: &str) -> bool {
    !set.is_empty() && set.iter().any(|item| item.eq_ignore_ascii_case(key))
}

fn is_allowed_ci(key: &str, allow: &BTreeSet<String>, strip: &BTreeSet<String>) -> bool {
    if !is_valid_env_key(key) {
        return false;
    }
    if contains_ci(strip, key) {
        return false;
    }
    let first = key.as_bytes()[0].to_ascii_uppercase();
    if matches!(first, b'A' | b'C' | b'D' | b'E')
        && (starts_with_ci(key, b"CODEDEN_")
            || starts_with_ci(key, b"AF_TEST_")
            || BLOCKED_EXACT.iter().any(|b| b.eq_ignore_ascii_case(key)))
    {
        return false;
    }
    if contains_ci(allow, key) {
        return true;
    }
    if is_secret_env_key(key) {
        return false;
    }
    if matches!(first, b'L' | b'X' | b'A')
        && ALLOWED_IDENT_PREFIXES
            .iter()
            .any(|prefix| matches_ident_prefix(key, prefix))
    {
        return true;
    }
    is_allowed_exact_ci(key)
}

pub fn should_keep_key(key: &str, allow: &BTreeSet<String>, strip: &BTreeSet<String>) -> bool {
    is_allowed_ci(key, allow, strip)
}

pub fn sanitize_map(
    input: &BTreeMap<String, String>,
    allow: &BTreeSet<String>,
    strip: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let mut output = BTreeMap::new();
    for (key, value) in input {
        if !is_valid_env_value(value) || !is_allowed_ci(key, allow, strip) {
            continue;
        }
        output.insert(key.clone(), value.clone());
    }
    output
}

pub fn sanitize_to_json_into(
    input: &BTreeMap<String, String>,
    allow: &BTreeSet<String>,
    strip: &BTreeSet<String>,
    out: &mut String,
) {
    out.push('{');
    let mut first = true;
    for (key, value) in input {
        if !is_valid_env_value(value) || !is_allowed_ci(key, allow, strip) {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        json::write_escaped_string(key, out);
        out.push(':');
        json::write_escaped_string(value, out);
    }
    out.push('}');
}

pub fn sanitize_to_json_string(
    input: &BTreeMap<String, String>,
    allow: &BTreeSet<String>,
    strip: &BTreeSet<String>,
) -> String {
    let mut out = String::with_capacity(input.len() * 24 + 2);
    sanitize_to_json_into(input, allow, strip, &mut out);
    out
}

pub fn collect_os_env() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (raw_key, raw_value) in std::env::vars_os() {
        let (Ok(key), Ok(value)) = (raw_key.into_string(), raw_value.into_string()) else {
            continue;
        };
        if is_valid_env_kv(&key, &value) {
            map.insert(key, value);
        }
    }
    map
}

pub fn collect_sanitized_os_env() -> BTreeMap<String, String> {
    let raw = collect_os_env();
    let empty = BTreeSet::new();
    sanitize_map(&raw, &empty, &empty)
}

pub fn parse_env_json(raw: &str) -> ExecResult<BTreeMap<String, String>> {
    let parsed = json::parse_borrowed(raw)?;
    let entries = parsed
        .as_object()
        .ok_or_else(|| ExecError::new("invalid_env_json", "env input must be a json object", 2))?;
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        let key_str = key.as_ref();
        if !is_valid_env_key(key_str) {
            return Err(ExecError::new(
                "invalid_env_json",
                error::concat_parts(&[
                    "invalid env key '",
                    key_str,
                    "': must be non-empty without '=' or NUL",
                ]),
                2,
            ));
        }
        let string_value = value.as_str().ok_or_else(|| {
            ExecError::new(
                "invalid_env_json",
                error::concat_parts(&["env value for '", key_str, "' must be a string"]),
                2,
            )
        })?;
        if !is_valid_env_value(string_value) {
            return Err(ExecError::new(
                "invalid_env_json",
                error::concat_parts(&["env value for '", key_str, "' must not contain NUL"]),
                2,
            ));
        }
        map.insert(key_str.to_string(), string_value.to_string());
    }
    Ok(map)
}

pub fn read_bounded_utf8_with_limit<R: Read>(
    mut reader: R,
    max_bytes: usize,
    label: &str,
) -> ExecResult<String> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let count = reader.read(&mut chunk).map_err(|err| {
            ExecError::io(error::io_err_msg(
                "failed reading ",
                &error::concat_parts(&[label, " from stdin"]),
                &err,
            ))
        })?;
        if count == 0 {
            break;
        }
        if bytes.len() + count > max_bytes {
            let mut msg = String::with_capacity(label.len() + 36);
            msg.push_str(label);
            msg.push_str(" exceeds ");
            error::push_u64(&mut msg, max_bytes as u64);
            msg.push_str(" bytes");
            return Err(ExecError::new("input_too_large", msg, 2));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    String::from_utf8(bytes)
        .map_err(|_| ExecError::new("invalid_utf8", "stdin is not valid utf-8", 2))
}

pub fn read_bounded_utf8<R: Read>(reader: R) -> ExecResult<String> {
    read_bounded_utf8_with_limit(reader, MAX_ENV_JSON_BYTES, "env json")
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
    fn enforces_allowlist_and_blocks_host_leaks() {
        let input = BTreeMap::from([
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("HOME".to_string(), "/home/dev".to_string()),
            ("LC_ALL".to_string(), "C.UTF-8".to_string()),
            (
                "XDG_CONFIG_HOME".to_string(),
                "/home/dev/.config".to_string(),
            ),
            ("AGENT_FLOW_CARD_ID".to_string(), "c1".to_string()),
            ("LD_PRELOAD".to_string(), "/tmp/evil.so".to_string()),
            (
                "DYLD_INSERT_LIBRARIES".to_string(),
                "/tmp/evil.dylib".to_string(),
            ),
            ("NODE_OPTIONS".to_string(), "--require /tmp/x".to_string()),
            ("PROXY_AUTH".to_string(), "Basic secret".to_string()),
            ("DB_PASS".to_string(), "pw".to_string()),
            ("CODEDEN_HOME".to_string(), "/tmp/cd".to_string()),
            ("codeden_debug".to_string(), "1".to_string()),
            ("AF_TEST_BYPASS".to_string(), "1".to_string()),
            ("ELECTRON_RUN_AS_NODE".to_string(), "1".to_string()),
            ("DBUS_SESSION_BUS_ADDRESS".to_string(), "unix:x".to_string()),
            ("AGENT_FLOW_SECRET_KEY".to_string(), "secret".to_string()),
            ("XDG_SESSION_TOKEN".to_string(), "tok".to_string()),
            ("UNLISTED_VAR".to_string(), "drop".to_string()),
            ("LC_".to_string(), "empty-suffix".to_string()),
            ("LC_BAD-NAME".to_string(), "bad-char".to_string()),
        ]);

        let sanitized = sanitize_map(&input, &BTreeSet::new(), &BTreeSet::new());
        assert_eq!(
            sanitized,
            BTreeMap::from([
                ("AGENT_FLOW_CARD_ID".to_string(), "c1".to_string()),
                ("HOME".to_string(), "/home/dev".to_string()),
                ("LC_ALL".to_string(), "C.UTF-8".to_string()),
                ("PATH".to_string(), "/usr/bin".to_string()),
                (
                    "XDG_CONFIG_HOME".to_string(),
                    "/home/dev/.config".to_string()
                ),
            ])
        );
    }

    #[test]
    fn case_insensitive_allow_and_strip_follow_ts_precedence() {
        let input = BTreeMap::from([
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("LANG".to_string(), "en_US.UTF-8".to_string()),
            ("XAI_API_KEY".to_string(), "xai-1".to_string()),
            ("UNLISTED_CUSTOM".to_string(), "yes".to_string()),
            ("CODEDEN_HOME".to_string(), "/tmp/cd".to_string()),
            ("ELECTRON_RUN_AS_NODE".to_string(), "1".to_string()),
            ("AF_TEST_MODE".to_string(), "1".to_string()),
            ("GEMINI_API_KEY".to_string(), "gem-1".to_string()),
        ]);

        let allow = BTreeSet::from([
            "xai_api_key".to_string(),
            "unlisted_custom".to_string(),
            "CODEDEN_HOME".to_string(),
            "ELECTRON_RUN_AS_NODE".to_string(),
            "AF_TEST_MODE".to_string(),
        ]);
        let strip = BTreeSet::from(["lang".to_string(), "GEMINI_API_KEY".to_string()]);

        let sanitized = sanitize_map(&input, &allow, &strip);
        assert_eq!(
            sanitized,
            BTreeMap::from([
                ("PATH".to_string(), "/usr/bin".to_string()),
                ("UNLISTED_CUSTOM".to_string(), "yes".to_string()),
                ("XAI_API_KEY".to_string(), "xai-1".to_string()),
            ])
        );

        let conflict = sanitize_map(
            &BTreeMap::from([("XAI_API_KEY".to_string(), "xai-1".to_string())]),
            &BTreeSet::from(["XAI_API_KEY".to_string()]),
            &BTreeSet::from(["xai_api_key".to_string()]),
        );
        assert!(conflict.is_empty());
    }

    #[test]
    fn rejects_invalid_keys_and_values_in_json() {
        assert_eq!(
            parse_env_json(r#"{"":"v"}"#).expect_err("empty key").code,
            "invalid_env_json"
        );
        assert_eq!(
            parse_env_json(r#"{"A=B":"v"}"#)
                .expect_err("equals in key")
                .code,
            "invalid_env_json"
        );
        assert_eq!(
            parse_env_json(r#"{"A\u0000B":"v"}"#)
                .expect_err("nul in key")
                .code,
            "invalid_env_json"
        );
        assert_eq!(
            parse_env_json(r#"{"PATH":"a\u0000b"}"#)
                .expect_err("nul in value")
                .code,
            "invalid_env_json"
        );
    }

    #[test]
    fn outputs_deterministic_sorted_json() {
        let input = parse_env_json(r#"{"Z_VAR":"2","PATH":"/bin","HOME":"/u","MY_TOKEN":"x"}"#)
            .expect("valid");
        let sanitized = sanitize_map(&input, &BTreeSet::new(), &BTreeSet::new());
        assert_eq!(
            to_json_object(&sanitized).to_json_string(),
            r#"{"HOME":"/u","PATH":"/bin"}"#
        );
    }

    #[test]
    fn sanitize_json_str_into_matches_owned_path_and_duplicate_keys() {
        let raw = r#"{"PATH":"/first","HOME":"/u","PATH":"/second","CUSTOM_OK":"1","MY_TOKEN":"x","AF_TEST_NO":"y"}"#;
        let allow_vec = vec!["custom_ok".to_string()];
        let strip_vec = vec!["home".to_string()];
        let allow_set: BTreeSet<String> = allow_vec.iter().cloned().collect();
        let strip_set: BTreeSet<String> = strip_vec.iter().cloned().collect();

        let owned_map = parse_env_json(raw).expect("parse owned");
        let expected = sanitize_to_json_string(&owned_map, &allow_set, &strip_set);

        let mut streamed = String::new();
        sanitize_json_str_into(raw, &allow_vec, &strip_vec, &mut streamed).expect("streamed");
        assert_eq!(streamed, expected);
        assert_eq!(streamed, r#"{"CUSTOM_OK":"1","PATH":"/second"}"#);
    }
}
