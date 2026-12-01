//! Claude host registration (multi r1 U2, packaging r1 §4.2·§4.5, #42·#177)
//! and the same JSON hook-file shape for Codex `.codex/hooks.json` (design
//! §32.x `feat/1b-codex-omp-adapters`).
//!
//! Managed hooks go into the machine-local, untracked
//! `.claude/settings.local.json` only, as
//! `<shell-quoted absolute installed binary> hook <name> [--host claude]`.
//! A managed entry is recognised by its command (argv0 = the installed
//! binary, argv1 = `hook`); every other key and hook is the user's and is
//! kept. `UserPromptSubmit` is not registered by default (#162): only the
//! explicit `af install --prompt-context` measurement treatment registers
//! the 1b `prompt-context` hook (design §32.x `feat/1b-prompt-context` — C-mid
//! H2 undecided, not adopted).

use std::path::Path;

use serde_json::{Map, Value, json};

pub const SETTINGS: &str = ".claude/settings.local.json";
/// The entry skill's name (`/agent-flow`).
pub const ENTRY_NAME: &str = "agent-flow";
pub const ENTRY_LINK: &str = ".claude/skills/agent-flow";

#[derive(Clone, Copy)]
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
const POST_SUCCESS: &[&str] = &["PostToolUse"];
const STOP: &[&str] = &["Stop"];
/// The edit tools of Claude, an exact alternation (#195).
pub const EDIT_MATCHER: &str = "Write|Edit|MultiEdit";

/// The five 1a hooks (packaging r1 §4.5), the 1b `session-compacting`
/// (§33.11) and `session-render` (§33.10), and the 1b `comment-checker`
/// and `stop-gate` (§32.x `feat/1b-hooks-3`), sorted by name.
pub const HOOKS: [ManagedHook; 9] = [
    ManagedHook {
        name: "bind-host-worktree",
        events: POST,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "comment-checker",
        events: POST_SUCCESS,
        host_flag: true,
        matcher: Some(EDIT_MATCHER),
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
        name: "stop-gate",
        events: STOP,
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

const EVENT_ORDER: [&str; 6] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SessionStart",
    "PreCompact",
    "Stop",
];

/// The 1b `prompt-context` hook (design §32.x `feat/1b-prompt-context`):
/// registered only by the explicit `--prompt-context` opt-in.
pub const PROMPT_CONTEXT: &str = "prompt-context";
/// The host timeout (seconds) of the `prompt-context` entry (§8.3 (5) "4s").
pub const PROMPT_CONTEXT_TIMEOUT_S: u64 = 4;
const PROMPT_SUBMIT: &[&str] = &["UserPromptSubmit"];

/// [`HOOKS`] plus `prompt-context`, sorted by name.
pub const HOOKS_WITH_PROMPT_CONTEXT: [ManagedHook; 10] = [
    HOOKS[0],
    HOOKS[1],
    HOOKS[2],
    HOOKS[3],
    ManagedHook {
        name: PROMPT_CONTEXT,
        events: PROMPT_SUBMIT,
        host_flag: true,
        matcher: None,
    },
    HOOKS[4],
    HOOKS[5],
    HOOKS[6],
    HOOKS[7],
    HOOKS[8],
];

const EVENT_ORDER_WITH_PROMPT_CONTEXT: [&str; 7] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SessionStart",
    "PreCompact",
    "Stop",
    "UserPromptSubmit",
];

/// A host whose registration is a merged JSON hook file of the Claude
/// shape (`hooks.<Event>[{matcher?, hooks[{type, command}]}]`): Claude
/// `.claude/settings.local.json` and Codex `.codex/hooks.json` (design
/// §32.x `feat/1b-codex-omp-adapters`).
pub struct Spec {
    pub host: &'static str,
    pub file: &'static str,
    pub hooks: &'static [ManagedHook],
    pub event_order: &'static [&'static str],
    /// Every managed command carries `--host <host>` (rule 4 attribution:
    /// only Claude's guard commands go without the flag).
    pub flag_all: bool,
    /// The portable form (design §32.x `feat/1b-multi` 1): the command runs
    /// `"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af`, never a machine path.
    pub portable: bool,
}

pub const CLAUDE: Spec = Spec {
    host: "claude",
    file: SETTINGS,
    hooks: &HOOKS,
    event_order: &EVENT_ORDER,
    flag_all: false,
    portable: false,
};

/// The tracked, shared Claude settings file of `install --registration
/// shared` (U2 (6), D-H4).
pub const SHARED_SETTINGS: &str = ".claude/settings.json";
/// The managed argv0 of a portable entry, compared before substitution
/// (the shell word as Claude's `/bin/sh -c` receives it, quotes removed).
pub const PORTABLE_ARGV0: &str = "$CLAUDE_PROJECT_DIR/.agent-flow/bin/af";
/// How a portable command spells it (the variable quoted, the path not).
const PORTABLE_COMMAND: &str = "\"$CLAUDE_PROJECT_DIR\"/.agent-flow/bin/af";
/// The leader link the portable command resolves through.
pub const PORTABLE_LINK: &str = ".agent-flow/bin/af";

pub const CLAUDE_SHARED: Spec = Spec {
    host: "claude",
    file: SHARED_SETTINGS,
    hooks: &HOOKS,
    event_order: &EVENT_ORDER,
    flag_all: false,
    portable: true,
};

/// The Claude registration with the `prompt-context` opt-in (design §32.x
/// `feat/1b-prompt-context`).
pub const CLAUDE_WITH_PROMPT_CONTEXT: Spec = Spec {
    host: "claude",
    file: SETTINGS,
    hooks: &HOOKS_WITH_PROMPT_CONTEXT,
    event_order: &EVENT_ORDER_WITH_PROMPT_CONTEXT,
    flag_all: false,
    portable: false,
};

/// The Claude registration an install writes: the default set, or the
/// default set plus `prompt-context` when it was opted into.
pub fn claude_spec(prompt_context: bool) -> &'static Spec {
    if prompt_context {
        &CLAUDE_WITH_PROMPT_CONTEXT
    } else {
        &CLAUDE
    }
}

/// Codex `.codex/hooks.json` (measured 0.165.0): PostToolUse fires on
/// failures too, so there is no failure block.
pub const CODEX_FILE: &str = ".codex/hooks.json";
const CODEX_POST: &[&str] = &["PostToolUse"];
/// Codex runs no PostToolUse after `apply_patch` (measured): its
/// comment-checker reads the patch at PreToolUse and never blocks it.
pub const CODEX_HOOKS: [ManagedHook; 9] = [
    ManagedHook {
        name: "bind-host-worktree",
        events: CODEX_POST,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "comment-checker",
        events: PRE,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "guard-host-worktree",
        events: PRE,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "guard-protected-branch",
        events: PRE,
        host_flag: true,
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
        events: CODEX_POST,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "stop-gate",
        events: STOP,
        host_flag: true,
        matcher: None,
    },
    ManagedHook {
        name: "worktree-tripwire",
        events: CODEX_POST,
        host_flag: true,
        matcher: None,
    },
];
const CODEX_EVENT_ORDER: [&str; 5] = [
    "PreToolUse",
    "PostToolUse",
    "SessionStart",
    "PreCompact",
    "Stop",
];

pub const CODEX: Spec = Spec {
    host: "codex",
    file: CODEX_FILE,
    hooks: &CODEX_HOOKS,
    event_order: &CODEX_EVENT_ORDER,
    flag_all: true,
    portable: false,
};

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
    Some(
        shell_words_with_home_prefix(command)?
            .into_iter()
            .map(|(word, _)| word)
            .collect(),
    )
}

fn has_unquoted_home_prefix(rest: &str) -> bool {
    !rest.starts_with("-/")
        && rest
            .bytes()
            .take(256)
            .find(|byte| !byte.is_ascii_alphanumeric() && !b"_.-".contains(byte))
            == Some(b'/')
}

pub fn shell_words_with_home_prefix(command: &str) -> Option<Vec<(String, bool)>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut home_prefix = false;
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
                    words.push((std::mem::take(&mut current), home_prefix));
                    in_word = false;
                    home_prefix = false;
                }
            }
            other => {
                if !in_word && other == '~' {
                    home_prefix = has_unquoted_home_prefix(chars.as_str());
                }
                in_word = true;
                current.push(other);
            }
        }
    }
    if in_word {
        words.push((current, home_prefix));
    }
    Some(words)
}

pub fn command(binary: &Path, hook: &ManagedHook) -> String {
    command_for(&CLAUDE, binary, hook)
}

pub fn command_for(spec: &Spec, binary: &Path, hook: &ManagedHook) -> String {
    let argv0 = if spec.portable {
        PORTABLE_COMMAND.to_owned()
    } else {
        shell_quote(&binary.to_string_lossy())
    };
    let mut out = format!("{argv0} hook {}", hook.name);
    if hook.host_flag || spec.flag_all {
        out.push_str(" --host ");
        out.push_str(spec.host);
    }
    out
}

/// The hook object of one managed entry: `{type, command}`, plus the host
/// timeout of `prompt-context`.
fn hook_object(spec: &Spec, binary: &Path, hook: &ManagedHook) -> Value {
    let mut object = json!({"type": "command", "command": command_for(spec, binary, hook)});
    if hook.name == PROMPT_CONTEXT {
        object["timeout"] = json!(PROMPT_CONTEXT_TIMEOUT_S);
    }
    object
}

/// Whether a registered command is a managed `af hook` entry of `binary`.
pub fn is_managed(command: &str, binary: &Path) -> bool {
    let Some(words) = shell_words(command) else {
        return false;
    };
    words.len() >= 2 && words[1] == "hook" && Path::new(&words[0]) == binary
}

/// [`is_managed`] for `spec`: a portable entry is recognised by its argv0
/// string before substitution — exactly [`PORTABLE_ARGV0`] (no expansion,
/// no path normalisation: `…/bin/../bin/af` is not managed).
pub fn is_managed_for(spec: &Spec, command: &str, binary: &Path) -> bool {
    if !spec.portable {
        return is_managed(command, binary);
    }
    let Some(words) = shell_words(command) else {
        return false;
    };
    words.len() >= 2 && words[1] == "hook" && words[0] == PORTABLE_ARGV0
}

/// The normalised projection of every managed entry (design §32.6,
/// v2.10.4): placement (file), event, the block's own keys (matcher and any
/// other option) and the whole hook object (type, command, options), as
/// sorted canonical JSON values. Anything that changes how a managed hook
/// runs changes the projection; keys outside managed entries do not.
pub fn managed_projection(settings: &Value, binary: &Path) -> Vec<Value> {
    managed_projection_for(&CLAUDE, settings, binary)
}

pub fn managed_projection_for(spec: &Spec, settings: &Value, binary: &Path) -> Vec<Value> {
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
                        && is_managed_for(spec, command, binary)
                    {
                        out.push(json!({
                            "file": spec.file,
                            "event": event,
                            "block": block_keys,
                            "hook": hook,
                        }));
                    }
                }
            }
        }
    }
    af_core::sort::by_key(&mut out, af_core::ledger::canonical);
    out
}

/// The projection of a correct registration.
pub fn expected_projection(binary: &Path, enabled: bool) -> Vec<Value> {
    expected_projection_for(&CLAUDE, binary, enabled)
}

pub fn expected_projection_for(spec: &Spec, binary: &Path, enabled: bool) -> Vec<Value> {
    let mut out = Vec::new();
    if enabled {
        for hook in spec.hooks {
            for event in hook.events {
                let block = match hook.matcher {
                    Some(m) => json!({"matcher": m}),
                    None => json!({}),
                };
                out.push(json!({
                    "file": spec.file,
                    "event": event,
                    "block": block,
                    "hook": hook_object(spec, binary, hook),
                }));
            }
        }
    }
    af_core::sort::by_key(&mut out, af_core::ledger::canonical);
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
    merge_for(&CLAUDE, existing, binary, enabled)
}

pub fn merge_for(
    spec: &Spec,
    existing: Option<Value>,
    binary: &Path,
    enabled: bool,
) -> Result<Value, String> {
    let file = spec.file;
    let mut root = match existing {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(format!("{file} is not a JSON object")),
    };
    let had_hooks = root.contains_key("hooks");
    let mut hooks = match root.remove("hooks") {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(format!("{file}: `hooks` is not an object")),
    };
    for (event, blocks) in hooks.iter_mut() {
        let Value::Array(list) = blocks else {
            return Err(format!("{file}: hooks.{event} is not an array"));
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
                    .is_some_and(|c| is_managed_for(spec, c, binary))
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
        for event in spec.event_order {
            let on: Vec<&ManagedHook> = spec
                .hooks
                .iter()
                .filter(|h| h.events.contains(event))
                .collect();
            // One block per (event, matcher), in the order the hooks list
            // them: Claude PostToolUse is the unmatched block and the
            // `Write|Edit|MultiEdit` block (§32.x feat/1b-hooks-3).
            let mut matchers: Vec<Option<&str>> = Vec::new();
            for hook in &on {
                if !matchers.contains(&hook.matcher) {
                    matchers.push(hook.matcher);
                }
            }
            let list = hooks
                .entry((*event).to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            for matcher in matchers {
                let entries: Vec<Value> = on
                    .iter()
                    .filter(|h| h.matcher == matcher)
                    .map(|h| hook_object(spec, binary, h))
                    .collect();
                let block = match matcher {
                    Some(m) => json!({"matcher": m, "hooks": entries}),
                    None => json!({"hooks": entries}),
                };
                list.as_array_mut().expect("checked above").push(block);
            }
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
    verify_for(&CLAUDE, settings, binary, enabled)
}

pub fn verify_for(spec: &Spec, settings: &Value, binary: &Path, enabled: bool) -> Vec<String> {
    if managed_projection_for(spec, settings, binary)
        == expected_projection_for(spec, binary, enabled)
    {
        Vec::new()
    } else {
        vec![format!(
            "{}: managed hooks differ from the expected registration",
            spec.file
        )]
    }
}

/// `kit.json.managed_hooks` for a Claude-only install.
pub fn managed_hooks_record(enabled: bool) -> Value {
    managed_hooks_for(if enabled { &["claude"] } else { &[] })
}

/// `kit.json.managed_hooks`: every managed hook with the hosts it is
/// registered for and the union of their event names (Claude's first).
pub fn managed_hooks_for(hosts: &[&str]) -> Value {
    managed_hooks_with(hosts, false)
}

/// [`managed_hooks_for`] with the `prompt-context` opt-in: that hook is
/// Claude's only (design §32.x `feat/1b-prompt-context`).
pub fn managed_hooks_with(hosts: &[&str], prompt_context: bool) -> Value {
    let mut map = Map::new();
    let set: &[ManagedHook] = if prompt_context {
        &HOOKS_WITH_PROMPT_CONTEXT
    } else {
        &HOOKS
    };
    for hook in set {
        let mut events: Vec<&str> = Vec::new();
        let mut on: Vec<&str> = Vec::new();
        for host in hosts {
            let names: &[&str] = match *host {
                "claude" => hook.events,
                "codex" => CODEX_HOOKS
                    .iter()
                    .find(|h| h.name == hook.name)
                    .map_or(&[], |h| h.events),
                "omp" | "pi" => crate::extension::events_of(hook.name),
                "agy" if crate::agy::HOOKS.contains(&hook.name) => &[crate::agy::EVENT],
                _ => &[],
            };
            if names.is_empty() {
                continue;
            }
            on.push(host);
            for name in names {
                if !events.contains(name) {
                    events.push(name);
                }
            }
        }
        if !on.is_empty() {
            map.insert(hook.name.to_owned(), json!({"events": events, "hosts": on}));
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
    fn portable_entries_carry_no_machine_value_and_match_only_their_literal_argv0() {
        let a = Path::new("/home/a/r/.git/agent-flow/kit/bin/af");
        let b = Path::new("/srv/b/.git/agent-flow/kit/bin/af");
        let one = merge_for(&CLAUDE_SHARED, None, a, true).unwrap();
        let two = merge_for(&CLAUDE_SHARED, None, b, true).unwrap();
        assert_eq!(one, two, "the shared file is the same in every clone");
        assert!(!serde_json::to_string(&one).unwrap().contains("/home/a"));
        assert!(verify_for(&CLAUDE_SHARED, &one, b, true).is_empty());
        let command = command_for(&CLAUDE_SHARED, a, &HOOKS[0]);
        assert_eq!(
            command,
            "\"$CLAUDE_PROJECT_DIR\"/.agent-flow/bin/af hook bind-host-worktree --host claude"
        );
        assert!(is_managed_for(&CLAUDE_SHARED, &command, a));
        assert!(
            !is_managed(&command, a),
            "a portable entry is not a local one"
        );
        for other in [
            "\"$CLAUDE_PROJECT_DIR\"/.agent-flow/bin/../bin/af hook bind-host-worktree",
            "$HOME/.agent-flow/bin/af hook bind-host-worktree",
            "/home/a/r/.git/agent-flow/kit/bin/af hook bind-host-worktree",
        ] {
            assert!(!is_managed_for(&CLAUDE_SHARED, other, a), "{other}");
        }
        // Removing the shared form leaves the user's keys.
        let mut with_user = one.clone();
        with_user["permissions"] = json!({"allow": ["Bash(ls:*)"]});
        let off = merge_for(&CLAUDE_SHARED, Some(with_user), a, false).unwrap();
        assert!(managed_projection_for(&CLAUDE_SHARED, &off, a).is_empty());
        assert_eq!(off["permissions"], json!({"allow": ["Bash(ls:*)"]}));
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
    fn the_prompt_context_opt_in_adds_one_claude_entry_with_a_timeout() {
        let binary = Path::new("/r/.git/agent-flow/kit/bin/af");
        let default = merge(None, binary, true).unwrap();
        assert!(default["hooks"].get("UserPromptSubmit").is_none());
        let spec = claude_spec(true);
        let opted = merge_for(spec, None, binary, true).unwrap();
        assert_eq!(
            opted["hooks"]["UserPromptSubmit"],
            json!([{"hooks": [{"type": "command", "timeout": 4,
                               "command": "/r/.git/agent-flow/kit/bin/af hook prompt-context --host claude"}]}])
        );
        assert!(verify_for(spec, &opted, binary, true).is_empty());
        // The default registration does not verify an opted-in file, and back.
        assert!(!verify(&opted, binary, true).is_empty());
        assert!(!verify_for(spec, &default, binary, true).is_empty());
        let again = merge(Some(opted), binary, true).unwrap();
        assert_eq!(again, default);
        let names = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert!(
            !names(&managed_hooks_for(&["claude", "codex"])).contains(&PROMPT_CONTEXT.to_owned())
        );
        assert_eq!(
            managed_hooks_with(&["claude", "codex"], true)[PROMPT_CONTEXT],
            json!({"events": ["UserPromptSubmit"], "hosts": ["claude"]})
        );
        let sorted: Vec<&str> = HOOKS_WITH_PROMPT_CONTEXT.iter().map(|h| h.name).collect();
        let mut by_name = sorted.clone();
        by_name.sort_unstable();
        assert_eq!(sorted, by_name);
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
