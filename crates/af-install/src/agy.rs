//! agy host registration (design §8.2 agy column, §33.8 agy column): one
//! named group `agent-flow` in the machine-local, untracked
//! `<checkout>/.agents/hooks.json`, `PreToolUse` only in stage 1 (the guards;
//! Stop, PostToolUse and SessionStart have nothing to act on without a
//! binding). Every other group of the file is the user's and is kept. The
//! shape of a group (`<Event>[{matcher, hooks[{type, command, timeout}]}]`)
//! follows the documented hook fields and is unmeasured (§33.15 M-2).
//! Nothing here reads or writes agy settings or its trust list.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::claude;

pub const FILE: &str = ".agents/hooks.json";
pub const GROUP: &str = "agent-flow";
pub const EVENT: &str = "PreToolUse";
pub const MATCHER: &str = "run_command|write_file|edit_file|read_file";
pub const TIMEOUT_S: u64 = 20;
pub const HOOKS: [&str; 2] = ["guard-host-worktree", "guard-protected-branch"];

pub fn command(binary: &Path, hook: &str) -> String {
    format!(
        "{} hook {hook} --host agy",
        claude::shell_quote(&binary.to_string_lossy())
    )
}

fn hook_object(binary: &Path, hook: &str) -> Value {
    json!({"type": "command", "command": command(binary, hook), "timeout": TIMEOUT_S})
}

fn group(binary: &Path) -> Value {
    let hooks: Vec<Value> = HOOKS.iter().map(|hook| hook_object(binary, hook)).collect();
    json!({(EVENT): [{"matcher": MATCHER, "hooks": hooks}]})
}

fn is_managed(hook: &Value, binary: &Path) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|command| claude::is_managed(command, binary))
}

fn root_of(existing: Option<Value>) -> Result<Map<String, Value>, String> {
    match existing {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(format!("{FILE} is not a JSON object")),
    }
}

pub fn merge(existing: Option<Value>, binary: &Path, enabled: bool) -> Result<Value, String> {
    let mut root = root_of(existing)?;
    root.remove(GROUP);
    if enabled {
        root.insert(GROUP.to_owned(), group(binary));
    }
    Ok(Value::Object(root))
}

pub fn remove_managed(
    value: Value,
    drop: impl Fn(&Value) -> bool,
) -> Result<(Value, usize), String> {
    let Value::Object(mut root) = value else {
        return Err("not a JSON object".to_owned());
    };
    let Some(Value::Object(events)) = root.get_mut(GROUP) else {
        return Ok((Value::Object(root), 0));
    };
    let mut removed = 0;
    for blocks in events.values_mut() {
        let Value::Array(list) = blocks else {
            continue;
        };
        let mut kept = Vec::new();
        for mut block in std::mem::take(list) {
            let Some(entries) = block.get_mut("hooks").and_then(Value::as_array_mut) else {
                kept.push(block);
                continue;
            };
            let before = entries.len();
            entries.retain(|hook| !drop(hook));
            removed += before - entries.len();
            if entries.is_empty() && before > 0 {
                continue;
            }
            kept.push(block);
        }
        *list = kept;
    }
    events.retain(|_, blocks| blocks.as_array().is_none_or(|list| !list.is_empty()));
    if events.is_empty() {
        root.remove(GROUP);
    }
    Ok((Value::Object(root), removed))
}

pub fn is_managed_hook(hook: &Value, binaries: &[std::path::PathBuf]) -> bool {
    binaries.iter().any(|binary| is_managed(hook, binary))
}

pub fn managed_projection(settings: &Value, binary: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(events) = settings.get(GROUP).and_then(Value::as_object) {
        for (event, blocks) in events {
            for block in blocks.as_array().into_iter().flatten() {
                let mut block_keys = block.as_object().cloned().unwrap_or_default();
                block_keys.remove("hooks");
                for hook in block
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if is_managed(hook, binary) {
                        out.push(json!({
                            "file": FILE,
                            "group": GROUP,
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

pub fn expected_projection(binary: &Path, enabled: bool) -> Vec<Value> {
    let mut out = Vec::new();
    if enabled {
        for hook in HOOKS {
            out.push(json!({
                "file": FILE,
                "group": GROUP,
                "event": EVENT,
                "block": {"matcher": MATCHER},
                "hook": hook_object(binary, hook),
            }));
        }
    }
    af_core::sort::by_key(&mut out, af_core::ledger::canonical);
    out
}

pub fn verify(settings: &Value, binary: &Path, enabled: bool) -> Vec<String> {
    if managed_projection(settings, binary) == expected_projection(binary, enabled) {
        Vec::new()
    } else {
        vec![format!(
            "{FILE}: managed hooks differ from the expected registration"
        )]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BINARY: &str = "/r/.git/agent-flow/kit/bin/af";

    #[test]
    fn the_group_registers_the_two_guards_on_pre_tool_use_only() {
        let merged = merge(None, Path::new(BINARY), true).unwrap();
        let events = merged[GROUP].as_object().unwrap();
        assert_eq!(events.keys().collect::<Vec<_>>(), vec![EVENT]);
        let [block] = events[EVENT].as_array().unwrap().as_slice() else {
            panic!("one block");
        };
        assert_eq!(block["matcher"], MATCHER);
        let commands: Vec<&str> = block["hooks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["command"].as_str().unwrap())
            .collect();
        assert_eq!(
            commands,
            vec![
                format!("{BINARY} hook guard-host-worktree --host agy"),
                format!("{BINARY} hook guard-protected-branch --host agy"),
            ]
        );
        assert!(
            block["hooks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|h| h["type"] == "command" && h["timeout"] == TIMEOUT_S)
        );
        assert!(verify(&merged, Path::new(BINARY), true).is_empty());
    }

    #[test]
    fn merge_keeps_other_groups_and_is_idempotent() {
        let binary = Path::new(BINARY);
        let theirs = json!({"theirs": {"Stop": [{"hooks": [{"type": "command", "command": "echo hi"}]}]},
                            (GROUP): {"PreToolUse": [{"hooks": [{"type": "command", "command": "stale"}]}]}});
        let once = merge(Some(theirs.clone()), binary, true).unwrap();
        assert_eq!(once["theirs"], theirs["theirs"]);
        assert_ne!(once[GROUP], theirs[GROUP]);
        assert_eq!(once, merge(Some(once.clone()), binary, true).unwrap());
        let off = merge(Some(once), binary, false).unwrap();
        assert_eq!(off, json!({"theirs": theirs["theirs"]}));
        assert!(merge(Some(json!([1])), binary, true).is_err());
    }

    #[test]
    fn removal_takes_only_managed_entries_out_of_our_group() {
        let binary = Path::new(BINARY);
        let mut merged = merge(Some(json!({"theirs": {"Stop": []}})), binary, true).unwrap();
        let mine = std::path::PathBuf::from(BINARY);
        let drop = |hook: &Value| is_managed_hook(hook, std::slice::from_ref(&mine));
        let (clean, removed) = remove_managed(merged.clone(), drop).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(clean, json!({"theirs": {"Stop": []}}));

        merged[GROUP][EVENT][0]["hooks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "command", "command": "echo mine"}));
        let (kept, removed) = remove_managed(merged, drop).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(
            kept[GROUP][EVENT][0]["hooks"],
            json!([{"type": "command", "command": "echo mine"}])
        );
    }

    #[test]
    fn a_stage_one_registration_has_no_stop_post_or_pre_invocation_hook() {
        let merged = merge(None, Path::new(BINARY), true).unwrap();
        let text = serde_json::to_string(&merged).unwrap();
        for event in [
            "Stop",
            "PostToolUse",
            "PreInvocation",
            "PostInvocation",
            "SessionStart",
        ] {
            assert!(!text.contains(event), "{event}");
        }
        assert!(!text.contains(&["trusted", "Workspaces"].concat()));
    }
}
