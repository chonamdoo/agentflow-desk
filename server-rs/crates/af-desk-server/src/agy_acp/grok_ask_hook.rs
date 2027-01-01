use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const PLUGIN_NAME: &str = "desk-ask-first";
const PLUGIN_DIR: &str = "grok-ask-first";
const SHELL_TOOL: &str = "^Bash$";
const OTHER_ASKED_TOOLS: &str = "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$";
const PLAIN_READ_COMMAND: &str = concat!(
    r#""cwd":"([^"]*)","workspaceRoot":"\1",.*"#,
    r#""toolName":"run_terminal_command","toolUseId":"[^"]*","toolInput":\{"command":"#,
    r#""(ls|pwd|cat|head|tail|wc|grep|git (status|diff|log|show))"#,
    r#"( (-[A-Za-z0-9]+|--(cached|name-only|oneline|short|staged|stat)|\.|"#,
    r#"(\./)?[A-Za-z0-9_][A-Za-z0-9_-]*([./][A-Za-z0-9_-]+)*/?))*"[,}]"#,
);
const ANSWER_TIMEOUT_SECS: u64 = 30;

pub(super) fn install(data_dir: &Path) -> std::io::Result<PathBuf> {
    let dir = std::path::absolute(data_dir)?.join(PLUGIN_DIR);
    let manifest = json!({
        "name": PLUGIN_NAME,
        "version": "1.0.0",
        "description": "Ask before every change",
    });
    let hooks = json!({
        "hooks": {
            "PreToolUse": [
                hook(SHELL_TOOL, &shell_command()),
                hook(OTHER_ASKED_TOOLS, &print_answer("ask")),
            ],
        },
    });
    for (path, content) in [
        (".grok-plugin/plugin.json", manifest),
        ("hooks/hooks.json", hooks),
    ] {
        write_if_changed(&dir.join(path), &content.to_string())?;
    }
    Ok(dir)
}

fn hook(matcher: &str, command: &str) -> Value {
    json!({
        "matcher": matcher,
        "hooks": [{
            "type": "command",
            "command": command,
            "timeout": ANSWER_TIMEOUT_SECS,
            "failClosed": true,
        }],
    })
}

fn shell_command() -> String {
    format!(
        "if grep -Eq '{PLAIN_READ_COMMAND}'; then {}; else {}; fi",
        print_answer("defer"),
        print_answer("ask"),
    )
}

fn print_answer(decision: &str) -> String {
    let answer = json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
        },
    });
    format!("printf '%s' '{answer}'")
}

fn write_if_changed(path: &Path, content: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|now| now == content) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let fresh = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&fresh, content)?;
    std::fs::rename(&fresh, path)
}

pub(super) fn is_on(listed: &Value) -> bool {
    let Some(hooks) = listed.pointer("/result/hooks").and_then(Value::as_array) else {
        return false;
    };
    [SHELL_TOOL, OTHER_ASKED_TOOLS].iter().all(|matcher| {
        hooks.iter().any(|hook| {
            hook["name"]
                .as_str()
                .is_some_and(|name| name.starts_with(&format!("plugin/{PLUGIN_NAME}/")))
                && hook["matcher"] == *matcher
                && hook["disabled"] == false
        })
    })
}

pub(super) fn hide_note(params: &mut Value) {
    let note = format!(" — hook 'plugin/{PLUGIN_NAME}/");
    if let Some(Value::String(title)) = params.pointer_mut("/toolCall/title")
        && let Some(at) = title.rfind(&note)
    {
        title.truncate(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn decision(cwd: &str, tool_input: &Value) -> String {
        let payload = format!(
            r#"{{"hookEventName":"pre_tool_use","cwd":"{cwd}","workspaceRoot":"/work","permissionMode":"default","toolName":"run_terminal_command","toolUseId":"call_0","toolInput":{tool_input},"toolInputTruncated":false}}"#
        );
        let mut shell = std::process::Command::new("sh")
            .args(["-c", &shell_command()])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        shell
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        let printed = shell.wait_with_output().unwrap().stdout;
        let answer: Value = serde_json::from_slice(&printed).unwrap();
        answer["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn only_plain_reads_inside_the_workspace_skip_the_question() {
        for command in ["ls -la src", "git status --short", "cat src/a.txt", "pwd"] {
            assert_eq!(
                decision("/work", &json!({"command": command})),
                "defer",
                "{command}"
            );
        }
        for command in [
            "ls; touch a",
            "ls && touch a",
            "ls $(touch a)",
            "ls > a",
            "ls\ntouch a",
            "cat ../a",
            "cat src/../../a",
            "cat /etc/hosts",
            "cat ~/.ssh/id",
            "cat .env",
            "git diff --output=a",
            "git -c core.fsmonitor=a status",
            "git push",
            "touch a \"toolInput\":{\"command\":\"ls\"}",
        ] {
            assert_eq!(
                decision("/work", &json!({"command": command})),
                "ask",
                "{command}"
            );
        }
        assert_eq!(decision("/elsewhere", &json!({"command": "ls"})), "ask");
    }
}
