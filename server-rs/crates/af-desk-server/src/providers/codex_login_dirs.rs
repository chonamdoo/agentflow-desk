use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::login_dirs::LoginDenyRun;

const PROFILE_NAME: &str = "afdesk_login_guard";
const READ_ONLY_MODE: &str = "sandbox_mode=\"read-only\"";
const WORKSPACE_WRITE_MODE: &str = "sandbox_mode=\"workspace-write\"";

#[derive(Debug, Default, PartialEq, Eq)]
struct UserSandbox {
    named_profile: Option<String>,
    network_access: bool,
    exclude_tmpdir: bool,
    exclude_slash_tmp: bool,
    writable_roots: Vec<String>,
}

fn quoted(value: &str) -> String {
    serde_json::Value::from(value).to_string()
}

fn closing_quote(text: &str) -> Option<usize> {
    let delimiter = ["\"\"\"", "'''", "\"", "'"]
        .into_iter()
        .find(|quote| text.starts_with(quote))?;
    let mut index = delimiter.len();
    while index < text.len() {
        let rest = &text[index..];
        if delimiter.starts_with('"') && rest.starts_with('\\') {
            index += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
        } else if rest.starts_with(delimiter) {
            return Some(index + delimiter.len());
        } else {
            index += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    Some(text.len())
}

fn split_top_level(text: &str, separators: &[char]) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0usize;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let Some(ch) = rest.chars().next() else { break };
        let len = match ch {
            '"' | '\'' => closing_quote(rest).unwrap_or(1),
            '#' => rest.find('\n').unwrap_or(rest.len()),
            _ => ch.len_utf8(),
        };
        match ch {
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && separators.contains(&ch) {
            parts.push(String::new());
        } else if ch != '#'
            && let Some(part) = parts.last_mut()
        {
            part.push_str(&rest[..len]);
        }
        index += len;
    }
    parts
}

fn bare_key(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\''))
        .collect()
}

fn unquoted(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some(literal) = raw
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return Some(literal.to_string());
    }
    serde_json::from_str(raw).ok()
}

fn config_values(raw: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    let mut section = String::new();
    for statement in split_top_level(raw, &['\n']) {
        let statement = statement.trim();
        if let Some(header) = statement
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = format!("{}.", bare_key(header));
            continue;
        }
        let Some((key, value)) = statement.split_once('=') else {
            continue;
        };
        let key = format!("{section}{}", bare_key(key));
        let value = value.trim();
        if let Some(table) = value
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            for entry in split_top_level(table, &[',', '\n']) {
                if let Some((name, inner)) = entry.split_once('=') {
                    values.insert(
                        format!("{key}.{}", bare_key(name)),
                        inner.trim().to_string(),
                    );
                }
            }
        } else {
            values.insert(key, value.to_string());
        }
    }
    values
}

impl UserSandbox {
    fn parse(raw: &str) -> Self {
        let values = config_values(raw);
        let enabled = |key: &str| {
            values
                .get(&format!("sandbox_workspace_write.{key}"))
                .is_some_and(|value| value == "true")
        };
        let writable_roots = values
            .get("sandbox_workspace_write.writable_roots")
            .and_then(|value| value.strip_prefix('[')?.strip_suffix(']'))
            .map(|items| {
                split_top_level(items, &[',', '\n'])
                    .iter()
                    .filter_map(|item| unquoted(item))
                    .filter(|root| Path::new(root).is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            named_profile: values
                .get("default_permissions")
                .and_then(|value| unquoted(value))
                .filter(|name| !name.is_empty() && !name.starts_with(':')),
            network_access: enabled("network_access"),
            exclude_tmpdir: enabled("exclude_tmpdir_env_var"),
            exclude_slash_tmp: enabled("exclude_slash_tmp"),
            writable_roots,
        }
    }

    fn load(args: &[String], run: &LoginDenyRun<'_>) -> Self {
        if args.iter().any(|arg| arg == "--ignore-user-config") {
            return Self::default();
        }
        let lookup = |key: &str| {
            run.env
                .get(key)
                .cloned()
                .or_else(|| {
                    (run.inherits_env && !run.env_remove.iter().any(|removed| removed == key))
                        .then(|| std::env::var(key).ok())
                        .flatten()
                })
                .filter(|value| !value.trim().is_empty())
        };
        let Some(home) = lookup("CODEX_HOME")
            .map(PathBuf::from)
            .or_else(|| lookup("HOME").map(|home| Path::new(&home).join(".codex")))
        else {
            return Self::default();
        };
        std::fs::read_to_string(home.join("config.toml"))
            .map(|raw| Self::parse(&raw))
            .unwrap_or_default()
    }
}

pub(super) fn deny_login_dirs(args: &mut Vec<String>, run: &LoginDenyRun<'_>) -> bool {
    let Some(mode_at) = args.windows(2).position(|pair| {
        (pair[0] == "--sandbox" && pair[1] == "read-only")
            || (pair[0] == "-c" && [READ_ONLY_MODE, WORKSPACE_WRITE_MODE].contains(&&*pair[1]))
    }) else {
        return false;
    };
    let writable = args[mode_at + 1] == WORKSPACE_WRITE_MODE;
    let user = UserSandbox::load(args, run);
    let mut filesystem: Vec<String> = run
        .dirs
        .roots()
        .map(|root| format!("{}=\"deny\"", quoted(&root.to_string_lossy())))
        .chain(
            run.dirs
                .own()
                .iter()
                .map(|own| format!("{}=\"read\"", quoted(&own.to_string_lossy()))),
        )
        .collect();
    let mut network = "";
    let base = match &user.named_profile {
        Some(name) => name.as_str(),
        None if writable => {
            let excluded = [
                (user.exclude_tmpdir, ":tmpdir"),
                (user.exclude_slash_tmp, ":slash_tmp"),
            ];
            filesystem.extend(
                excluded
                    .into_iter()
                    .filter(|(excluded, _)| *excluded)
                    .map(|(_, name)| format!("\"{name}\"=\"read\"")),
            );
            filesystem.extend(
                user.writable_roots
                    .iter()
                    .filter(|root| !run.dirs.blocks(Path::new(root)))
                    .map(|root| format!("{}=\"write\"", quoted(root))),
            );
            if user.network_access {
                network = ",network={enabled=true}";
            }
            ":workspace"
        }
        None => ":read-only",
    };
    let mode = if writable {
        WORKSPACE_WRITE_MODE
    } else {
        READ_ONLY_MODE
    };
    args.splice(
        mode_at..mode_at + 2,
        [
            "-c".to_string(),
            mode.to_string(),
            "-c".to_string(),
            format!("default_permissions=\"{PROFILE_NAME}\""),
            "-c".to_string(),
            format!(
                "permissions.{PROFILE_NAME}={{extends={},filesystem={{{}}}{network}}}",
                quoted(base),
                filesystem.join(",")
            ),
        ],
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_sandbox_reads_sections_inline_tables_and_ignores_lookalikes() {
        let section = r#"
model = "x" # [sandbox_workspace_write]
notes = """
[sandbox_workspace_write]
network_access = true
"""
[sandbox_workspace_write]
exclude_slash_tmp = true
writable_roots = [
  "/a b", # network_access = true
  '/c',
  "relative",
]
[other]
network_access = true
"#;
        assert_eq!(
            UserSandbox::parse(section),
            UserSandbox {
                exclude_slash_tmp: true,
                writable_roots: vec!["/a b".to_string(), "/c".to_string()],
                ..UserSandbox::default()
            }
        );
        let inline = "default_permissions = \"mine\"\nsandbox_workspace_write = { network_access = true, exclude_tmpdir_env_var = true }\n";
        assert_eq!(
            UserSandbox::parse(inline),
            UserSandbox {
                named_profile: Some("mine".to_string()),
                network_access: true,
                exclude_tmpdir: true,
                ..UserSandbox::default()
            }
        );
        let dotted =
            "sandbox_workspace_write.network_access = true\ndefault_permissions = \":workspace\"";
        assert_eq!(
            UserSandbox::parse(dotted),
            UserSandbox {
                network_access: true,
                ..UserSandbox::default()
            }
        );
        assert_eq!(
            UserSandbox::parse("a = \"unterminated\n["),
            UserSandbox::default()
        );
    }
}
