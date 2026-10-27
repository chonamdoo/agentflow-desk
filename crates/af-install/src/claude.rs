//! Claude host registration (multi r1 U2, packaging r1 §4.2·§4.5, #42·#177).
//!
//! Managed hooks go into the machine-local, untracked
//! `.claude/settings.local.json` only, as
//! `<shell-quoted absolute installed binary> hook <name> [--host claude]`.
//! A managed entry is recognised by its command (argv0 = the installed
//! binary, argv1 = `hook`); every other key and hook is the user's and is
//! kept. `UserPromptSubmit` is never registered (#162, 1a).

use std::path::Path;

use serde_json::{Map, Value, json};

pub const SETTINGS: &str = ".claude/settings.local.json";
pub const ENTRY_LINK: &str = ".claude/skills/agent-flow";

pub struct ManagedHook {
    pub name: &'static str,
    pub events: &'static [&'static str],
    /// The hook takes `--host claude` (the recorders bound to a host, #328).
    pub host_flag: bool,
}

const PRE: &[&str] = &["PreToolUse"];
const POST: &[&str] = &["PostToolUse", "PostToolUseFailure"];

/// The five 1a hooks (packaging r1 §4.5), sorted by name.
pub const HOOKS: [ManagedHook; 5] = [
    ManagedHook {
        name: "bind-host-worktree",
        events: POST,
        host_flag: true,
    },
    ManagedHook {
        name: "guard-host-worktree",
        events: PRE,
        host_flag: false,
    },
    ManagedHook {
        name: "guard-protected-branch",
        events: PRE,
        host_flag: false,
    },
    ManagedHook {
        name: "spool-command-run",
        events: POST,
        host_flag: true,
    },
    ManagedHook {
        name: "worktree-tripwire",
        events: POST,
        host_flag: false,
    },
];

const EVENT_ORDER: [&str; 3] = ["PreToolUse", "PostToolUse", "PostToolUseFailure"];

/// POSIX shell quoting (the same output as Python's `shlex.quote`).
pub fn shell_quote(word: &str) -> String {
    let safe = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b));
    if safe {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\"'\"'"))
    }
}

/// Split a command string into shell words (quotes and backslashes; no
/// expansion). `None` for unterminated quotes.
pub fn shell_words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        other => current.push(other),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            let next = chars.next()?;
                            if !matches!(next, '"' | '\\' | '$' | '`') {
                                current.push('\\');
                            }
                            current.push(next);
                        }
                        other => current.push(other),
                    }
                }
            }
            '\\' => {
                in_word = true;
                current.push(chars.next()?);
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            other => {
                in_word = true;
                current.push(other);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    Some(words)
}

pub fn command(binary: &Path, hook: &ManagedHook) -> String {
    let mut out = format!(
        "{} hook {}",
        shell_quote(&binary.to_string_lossy()),
        hook.name
    );
    if hook.host_flag {
        out.push_str(" --host claude");
    }
    out
}

/// Whether a registered command is a managed `af hook` entry of `binary`.
pub fn is_managed(command: &str, binary: &Path) -> bool {
    let Some(words) = shell_words(command) else {
        return false;
    };
    words.len() >= 2 && words[1] == "hook" && Path::new(&words[0]) == binary
}

/// (event, command) of every managed entry in a settings object.
pub fn managed_projection(settings: &Value, binary: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(hooks) = settings.get("hooks").and_then(Value::as_object) {
        for (event, blocks) in hooks {
            for block in blocks.as_array().into_iter().flatten() {
                for hook in block
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(command) = hook.get("command").and_then(Value::as_str)
                        && is_managed(command, binary)
                    {
                        out.push((event.clone(), command.to_owned()));
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// The digest recorded in `host_registrations.claude.digest`: the managed
/// projection only, so user edits elsewhere in the file do not change it.
pub fn projection_digest(projection: &[(String, String)]) -> String {
    let value = Value::Array(
        projection
            .iter()
            .map(|(e, c)| json!({"event": e, "command": c}))
            .collect(),
    );
    crate::fsutil::sha256_hex(&af_core::ledger::canonical(&value))
}

/// Merge the managed entries into `existing` (a JSON object or absent).
pub fn merge(existing: Option<Value>, binary: &Path, enabled: bool) -> Result<Value, String> {
    let mut root = match existing {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(format!("{SETTINGS} is not a JSON object")),
    };
    let had_hooks = root.contains_key("hooks");
    let mut hooks = match root.remove("hooks") {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(format!("{SETTINGS}: `hooks` is not an object")),
    };
    for (event, blocks) in hooks.iter_mut() {
        let Value::Array(list) = blocks else {
            return Err(format!("{SETTINGS}: hooks.{event} is not an array"));
        };
        let mut kept = Vec::new();
        for mut block in std::mem::take(list) {
            let Some(entries) = block.get_mut("hooks").and_then(Value::as_array_mut) else {
                kept.push(block);
                continue;
            };
            let before = entries.len();
            entries.retain(|h| {
                !h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|c| is_managed(c, binary))
            });
            if entries.is_empty() && before > 0 {
                continue;
            }
            kept.push(block);
        }
        *list = kept;
    }
    hooks.retain(|_, blocks| blocks.as_array().is_none_or(|l| !l.is_empty()));
    if enabled {
        for event in EVENT_ORDER {
            let entries: Vec<Value> = HOOKS
                .iter()
                .filter(|h| h.events.contains(&event))
                .map(|h| json!({"type": "command", "command": command(binary, h)}))
                .collect();
            let list = hooks
                .entry(event.to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            list.as_array_mut()
                .expect("checked above")
                .push(json!({"hooks": entries}));
        }
    }
    if had_hooks || !hooks.is_empty() {
        root.insert("hooks".to_owned(), Value::Object(hooks));
    }
    Ok(Value::Object(root))
}

/// Self-verification (packaging r1 §5.1 (8)): with hooks enabled every
/// managed hook is registered exactly once per event and nothing else is
/// managed; with hooks disabled no managed entry remains.
pub fn verify(settings: &Value, binary: &Path, enabled: bool) -> Vec<String> {
    let projection = managed_projection(settings, binary);
    let mut expected: Vec<(String, String)> = Vec::new();
    if enabled {
        for hook in &HOOKS {
            for event in hook.events {
                expected.push(((*event).to_owned(), command(binary, hook)));
            }
        }
    }
    expected.sort();
    if projection == expected {
        Vec::new()
    } else {
        vec![format!(
            "{SETTINGS}: managed hooks differ from the expected registration"
        )]
    }
}

/// `kit.json.managed_hooks`.
pub fn managed_hooks_record(enabled: bool) -> Value {
    let mut map = Map::new();
    if enabled {
        for hook in &HOOKS {
            map.insert(
                hook.name.to_owned(),
                json!({"events": hook.events, "hosts": ["claude"]}),
            );
        }
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_round_trips() {
        for word in ["/a/b", "/my repo/af", "/it's/af", "", "a\"b"] {
            let quoted = shell_quote(word);
            assert_eq!(shell_words(&quoted).unwrap(), vec![word.to_owned()]);
        }
        assert_eq!(shell_quote("/a/b-c_d.e"), "/a/b-c_d.e");
    }

    #[test]
    fn merge_is_idempotent_and_keeps_custom_entries() {
        let binary = Path::new("/r/.git/agent-flow/kit/bin/af");
        let custom = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo hi"}]}]}, "env": {"A": "1"}});
        let once = merge(Some(custom.clone()), binary, true).unwrap();
        let twice = merge(Some(once.clone()), binary, true).unwrap();
        assert_eq!(once, twice);
        assert!(verify(&twice, binary, true).is_empty());
        assert_eq!(twice["env"], json!({"A": "1"}));
        let off = merge(Some(twice), binary, false).unwrap();
        assert!(managed_projection(&off, binary).is_empty());
        assert_eq!(off["hooks"]["PreToolUse"], custom["hooks"]["PreToolUse"]);
        assert!(off["hooks"].get("PostToolUse").is_none());
    }
}
