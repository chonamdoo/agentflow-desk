use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use crate::error::{ExecError, ExecResult};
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

const ALLOWED_EXACT: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "USERNAME",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "TERM",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "FORCE_COLOR",
    "NO_COLOR",
    "CLICOLOR",
    "CLICOLOR_FORCE",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TZ",
    "CI",
    "SHLVL",
    "PWD",
    "OLDPWD",
    "EDITOR",
    "VISUAL",
    "PAGER",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "COMSPEC",
    "WINDIR",
    "OS",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "NUMBER_OF_PROCESSORS",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "NODE_ENV",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "BUN_INSTALL",
    "PNPM_HOME",
    "VOLTA_HOME",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "GEMINI_CLI_HOME",
    "CURSOR_CONFIG_DIR",
    "GH_CONFIG_DIR",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_GEMINI_BASE_URL",
    "OPENCODE_CONFIG_CONTENT",
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_DIR",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "AGENT_FLOW_STATE_ROOT",
    "AF_RUN",
    "AF_RUN_ID",
    "AF_SCOPE_LEAF",
    "AF_CARD_ID",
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
    SECRET_SUFFIXES.iter().any(|suffix| {
        bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    })
}

fn to_upper_set(keys: &BTreeSet<String>) -> BTreeSet<String> {
    keys.iter().map(|key| key.to_uppercase()).collect()
}

fn is_allowed_with_upper_sets(
    key: &str,
    allow_upper: &BTreeSet<String>,
    strip_upper: &BTreeSet<String>,
) -> bool {
    if !is_valid_env_key(key) {
        return false;
    }
    let upper = key.to_uppercase();
    if strip_upper.contains(&upper) {
        return false;
    }
    if starts_with_ci(key, b"CODEDEN_")
        || starts_with_ci(key, b"AF_TEST_")
        || BLOCKED_EXACT.contains(&upper.as_str())
    {
        return false;
    }
    if allow_upper.contains(&upper) {
        return true;
    }
    if is_secret_env_key(key) {
        return false;
    }
    if ALLOWED_EXACT.contains(&upper.as_str()) {
        return true;
    }
    ALLOWED_IDENT_PREFIXES
        .iter()
        .any(|prefix| matches_ident_prefix(key, prefix))
}

pub fn should_keep_key(key: &str, allow: &BTreeSet<String>, strip: &BTreeSet<String>) -> bool {
    let allow_upper = to_upper_set(allow);
    let strip_upper = to_upper_set(strip);
    is_allowed_with_upper_sets(key, &allow_upper, &strip_upper)
}

pub fn sanitize_map(
    input: &BTreeMap<String, String>,
    allow: &BTreeSet<String>,
    strip: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let allow_upper = to_upper_set(allow);
    let strip_upper = to_upper_set(strip);
    let mut output = BTreeMap::new();
    for (key, value) in input {
        if !is_valid_env_value(value)
            || !is_allowed_with_upper_sets(key, &allow_upper, &strip_upper)
        {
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
    let allow_upper = to_upper_set(allow);
    let strip_upper = to_upper_set(strip);
    let mut out = String::with_capacity(input.len() * 24 + 2);
    out.push('{');
    let mut first = true;
    for (key, value) in input {
        if !is_valid_env_value(value)
            || !is_allowed_with_upper_sets(key, &allow_upper, &strip_upper)
        {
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
    let parsed = json::parse(raw)?;
    let entries = parsed
        .as_object()
        .ok_or_else(|| ExecError::new("invalid_env_json", "env input must be a json object", 2))?;
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        if !is_valid_env_key(key) {
            return Err(ExecError::new(
                "invalid_env_json",
                format!("invalid env key '{key}': must be non-empty without '=' or NUL"),
                2,
            ));
        }
        let string_value = value.as_str().ok_or_else(|| {
            ExecError::new(
                "invalid_env_json",
                format!("env value for '{key}' must be a string"),
                2,
            )
        })?;
        if !is_valid_env_value(string_value) {
            return Err(ExecError::new(
                "invalid_env_json",
                format!("env value for '{key}' must not contain NUL"),
                2,
            ));
        }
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
}
