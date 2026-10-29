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
/// The entry skill's name (`/agent-flow`).
pub const ENTRY_NAME: &str = "agent-flow";
pub const ENTRY_LINK: &str = ".claude/skills/agent-flow";

pub struct ManagedHook {
    pub name: &'static str,
    pub events: &'static [&'static str],
    /// The hook takes `--host claude` (the recorders bound to a host, #328).
    pub host_flag: bool,
    /// The block `matcher` (SessionStart sources, §33.10); `None` = none.
    pub matcher: Option<&'static str>,
}

const PRE: &[&str] = &["PreToolUse"];
const POST: &[&str] = &["PostToolUse", "PostToolUseFailure"];
const SESSION_START: &[&str] = &["SessionStart"];
const PRE_COMPACT: &[&str] = &["PreCompact"];

/// The five 1a hooks (packaging r1 §4.5) and the 1b `session-compacting`
/// (§33.11) and `session-render` (§33.10), sorted by name.
pub const HOOKS: [ManagedHook; 7] = [
    ManagedHook {
        name: "bind-host-worktree",
        events: POST,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "guard-host-worktree",
        events: PRE,
        host_flag: false,
        matcher: None,
    },
    ManagedHook {
        name: "guard-protected-branch",
        events: PRE,
        host_flag: false,
        matcher: None,
    },
    ManagedHook {
        name: "session-compacting",
        events: PRE_COMPACT,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "session-render",
        events: SESSION_START,
        host_flag: true,
        matcher: Some("compact|resume"),
    },
    ManagedHook {
        name: "spool-command-run",
        events: POST,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "worktree-tripwire",
        events: POST,
        host_flag: false,
        matcher: None,
    },
];

const EVENT_ORDER: [&str; 5] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SessionStart",
    "PreCompact",
];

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

/// The normalised projection of every managed entry (design §32.6,
/// v2.10.4): placement (file), event, the block's own keys (matcher and any
/// other option) and the whole hook object (type, command, options), as
/// sorted canonical JSON values. Anything that changes how a managed hook
/// runs changes the projection; keys outside managed entries do not.
pub fn managed_projection(settings: &Value, binary: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(hooks) = settings.get("hooks").and_then(Value::as_object) {
        for (event, blocks) in hooks {
            for block in blocks.as_array().into_iter().flatten() {
                let mut block_keys = block.as_object().cloned().unwrap_or_default();
                block_keys.remove("hooks");
                for hook in block
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(command) = hook.get("command").and_then(Value::as_str)
                        && is_managed(command, binary)
                    {
                        out.push(json!({
                            "file": SETTINGS,
                            "event": event,
                            "block": block_keys,
                            "hook": hook,
                        }));
                    }
                }
            }
        }
    }
    out.sort_by_key(af_core::ledger::canonical);
    out
}

/// The projection of a correct registration.
pub fn expected_projection(binary: &Path, enabled: bool) -> Vec<Value> {
    let mut out = Vec::new();
    if enabled {
        for hook in &HOOKS {
            for event in hook.events {
                let block = match hook.matcher {
                    Some(m) => json!({"matcher": m}),
                    None => json!({}),
                };
                out.push(json!({
                    "file": SETTINGS,
                    "event": event,
                    "block": block,
                    "hook": {"type": "command", "command": command(binary, hook)},
                }));
            }
        }
    }
    out.sort_by_key(af_core::ledger::canonical);
    out
}

/// The digest recorded in `host_registrations.claude.digest`.
pub fn projection_digest(projection: &[Value]) -> String {
    crate::fsutil::sha256_hex(&af_core::ledger::canonical(&Value::Array(
        projection.to_vec(),
    )))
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
            // One block per event; a SessionStart block carries its matcher.
            let matcher = HOOKS
                .iter()
                .find(|h| h.events.contains(&event))
                .and_then(|h| h.matcher);
            let block = match matcher {
                Some(m) => json!({"matcher": m, "hooks": entries}),
                None => json!({"hooks": entries}),
            };
            list.as_array_mut().expect("checked above").push(block);
        }
    }
    if had_hooks || !hooks.is_empty() {
        root.insert("hooks".to_owned(), Value::Object(hooks));
    }
    Ok(Value::Object(root))
}

/// Remove every hook object `drop` selects from `hooks.<event>[].hooks[]`
/// of a registration file (uninstall and v1 residue removal, §32.x
/// feat/1b-uninstall-v1). A block left without hooks goes, an event left
/// without blocks goes, and `hooks` goes when it is left empty by a removal.
/// Every other key, block and hook stays as it is (#42). Returns the new
/// value and the removed `(event, hook)` pairs.
pub fn remove_hooks(
    value: Value,
    drop: impl Fn(&Value) -> bool,
) -> Result<(Value, Vec<(String, Value)>), String> {
    let Value::Object(mut root) = value else {
        return Err("not a JSON object".to_owned());
    };
    let mut removed = Vec::new();
    let Some(hooks) = root.get_mut("hooks") else {
        return Ok((Value::Object(root), removed));
    };
    let Value::Object(events) = hooks else {
        return Err("`hooks` is not an object".to_owned());
    };
    for (event, blocks) in events.iter_mut() {
        let Value::Array(list) = blocks else {
            return Err(format!("hooks.{event} is not an array"));
        };
        let mut kept = Vec::new();
        for mut block in std::mem::take(list) {
            let Some(entries) = block.get_mut("hooks").and_then(Value::as_array_mut) else {
                kept.push(block);
                continue;
            };
            let before = entries.len();
            let mut stay = Vec::new();
            for hook in std::mem::take(entries) {
                if drop(&hook) {
                    removed.push((event.clone(), hook));
                } else {
                    stay.push(hook);
                }
            }
            *entries = stay;
            if entries.is_empty() && before > 0 {
                continue;
            }
            kept.push(block);
        }
        *list = kept;
    }
    if !removed.is_empty() {
        events.retain(|_, blocks| blocks.as_array().is_none_or(|l| !l.is_empty()));
        if events.is_empty() {
            root.remove("hooks");
        }
    }
    Ok((Value::Object(root), removed))
}

/// Self-verification (packaging r1 §5.1 (8)): with hooks enabled every
/// managed hook is registered exactly once per event and nothing else is
/// managed; with hooks disabled no managed entry remains.
pub fn verify(settings: &Value, binary: &Path, enabled: bool) -> Vec<String> {
    if managed_projection(settings, binary) == expected_projection(binary, enabled) {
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

    #[test]
    fn remove_hooks_drops_only_selected_entries_and_emptied_containers() {
        let binary = Path::new("/r/.git/agent-flow/kit/bin/af");
        let custom = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo hi"}]}]}, "env": {"A": "1"}});
        let installed = merge(Some(custom.clone()), binary, true).unwrap();
        let managed = |h: &Value| {
            h.get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| is_managed(c, binary))
        };
        let (back, removed) = remove_hooks(installed, managed).unwrap();
        assert_eq!(back, custom);
        assert_eq!(removed.len(), expected_projection(binary, true).len());
        let only = merge(None, binary, true).unwrap();
        assert_eq!(remove_hooks(only, managed).unwrap().0, json!({}));
        let untouched = json!({"hooks": {}});
        assert_eq!(
            remove_hooks(untouched.clone(), managed).unwrap().0,
            untouched
        );
        assert!(remove_hooks(json!([]), managed).is_err());
    }

    #[test]
    fn a_matcher_added_to_a_managed_block_changes_the_projection() {
        let binary = Path::new("/r/.git/agent-flow/kit/bin/af");
        let mut settings = merge(None, binary, true).unwrap();
        let before = projection_digest(&managed_projection(&settings, binary));
        assert_eq!(
            before,
            projection_digest(&expected_projection(binary, true))
        );
        settings["hooks"]["PreToolUse"][0]["matcher"] = json!("Read");
        assert_ne!(
            projection_digest(&managed_projection(&settings, binary)),
            before
        );
        assert!(!verify(&settings, binary, true).is_empty());
    }
}
