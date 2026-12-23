use std::collections::HashMap;

use serde_json::Value;

use super::live_progress::{
    NormalizedItemStatus, NormalizedProgressEvent, parse_item_status_for_event, value_to_id,
};
use super::tool_calls::{
    FileChange, FileChangeKind, NormalizedToolCall, ToolAction, describe_named_tool, edit_title,
    is_shown_as_another_item, number_at, run_title, server_tool, text_at, text_blocks,
    without_shell_wrapper,
};

const MAX_KEPT_RUNNING_OUTPUT_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct StreamToolCalls {
    open: HashMap<String, NormalizedToolCall>,
}

impl StreamToolCalls {
    pub(super) fn claude_started(
        &mut self,
        call_id: String,
        name: &str,
        input: Option<&Value>,
        parent_child_id: Option<String>,
    ) -> Option<NormalizedProgressEvent> {
        if is_shown_as_another_item(name) {
            return None;
        }
        let (title, action) = describe_named_tool(name, input.unwrap_or(&Value::Null));
        let mut call = NormalizedToolCall::new(call_id, name, title, action);
        call.input = input.cloned();
        call.parent_child_id = parent_child_id;
        Some(self.report(call))
    }

    pub(super) fn claude_ended(
        &mut self,
        call_id: &str,
        content: Option<&Value>,
        is_error: bool,
        details: Option<&Value>,
    ) -> Option<NormalizedProgressEvent> {
        let mut call = self.open.remove(call_id)?;
        call.output = content.and_then(text_blocks);
        let text = call.output.as_deref().unwrap_or_default();
        let reported_exit = is_error.then(|| reported_exit_code(text)).flatten();
        let mut status = if !is_error {
            NormalizedItemStatus::Completed
        } else if reported_exit.is_none() && says_refused(text) {
            NormalizedItemStatus::Declined
        } else {
            NormalizedItemStatus::Failed
        };
        match &mut call.action {
            ToolAction::Command { exit_code, .. } => {
                *exit_code = reported_exit;
                if details
                    .and_then(|details| details.get("interrupted"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    status = NormalizedItemStatus::Cancelled;
                }
            }
            ToolAction::FileEdit { changes } if !is_error => {
                if let Some(change) = details.and_then(|details| edited_file(details, changes)) {
                    *changes = vec![change];
                }
            }
            ToolAction::FileEdit { .. }
            | ToolAction::FileRead { .. }
            | ToolAction::Search { .. }
            | ToolAction::Web { .. }
            | ToolAction::Mcp { .. }
            | ToolAction::Browser { .. }
            | ToolAction::Other => {}
        }
        call.end_with(status);
        Some(self.report(call))
    }

    pub(super) fn codex_item(
        &mut self,
        event_type: &str,
        item: &Value,
    ) -> Option<NormalizedProgressEvent> {
        let call_id = item.get("id").and_then(value_to_id)?;
        let mut call = codex_call(call_id, item)?;
        if call.output.is_none()
            && let Some(earlier) = self.open.get_mut(&call.call_id)
        {
            call.output = earlier.output.take();
            call.dropped_output_bytes = earlier.dropped_output_bytes;
        }
        let status =
            parse_item_status_for_event(event_type, item.get("status").and_then(Value::as_str));
        call.end_with(
            if event_type == "item.completed" && status == NormalizedItemStatus::InProgress {
                NormalizedItemStatus::Completed
            } else {
                status
            },
        );
        Some(self.report(call))
    }

    pub(super) fn codex_output(&mut self, params: &Value) -> Option<NormalizedProgressEvent> {
        let call_id = params
            .get("itemId")
            .or_else(|| params.get("item_id"))
            .and_then(value_to_id)?;
        let piece = params.get("delta").and_then(Value::as_str)?;
        let call = self.open.get_mut(&call_id)?;
        let output = call.output.get_or_insert_default();
        output.push_str(piece);
        if output.len() > MAX_KEPT_RUNNING_OUTPUT_BYTES {
            let mut half = output.len() - MAX_KEPT_RUNNING_OUTPUT_BYTES / 2;
            while !output.is_char_boundary(half) {
                half += 1;
            }
            let cut = output[half..]
                .find('\n')
                .filter(|offset| *offset < MAX_KEPT_RUNNING_OUTPUT_BYTES / 4)
                .map_or(half, |offset| half + offset + 1);
            output.drain(..cut);
            call.dropped_output_bytes += cut;
        }
        piece
            .contains('\n')
            .then(|| NormalizedProgressEvent::ToolCall(Box::new(call.clone())))
    }

    fn report(&mut self, call: NormalizedToolCall) -> NormalizedProgressEvent {
        if call.status.is_terminal() {
            self.open.remove(&call.call_id);
        } else {
            self.open.insert(call.call_id.clone(), call.clone());
        }
        NormalizedProgressEvent::ToolCall(Box::new(call))
    }
}

fn reported_exit_code(text: &str) -> Option<i64> {
    let digits: String = text
        .strip_prefix("Exit code ")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn says_refused(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["denied", "declined", "rejected", "doesn't want"]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn edited_file(details: &Value, planned: &[FileChange]) -> Option<FileChange> {
    let path = text_at(details, &["filePath"])
        .or_else(|| planned.first().map(|change| change.path.clone()))?;
    let created = details.get("type").and_then(Value::as_str) == Some("create");
    let hunks = details
        .get("structuredPatch")
        .and_then(Value::as_array)
        .filter(|hunks| !hunks.is_empty());
    let mut change = FileChange::new(
        path,
        if created {
            FileChangeKind::Add
        } else {
            FileChangeKind::Modify
        },
    );
    if let Some(hunks) = hunks {
        let mut diff = format!("--- a/{0}\n+++ b/{0}", change.path);
        for hunk in hunks {
            let number = |key: &str| number_at(hunk, &[key]).unwrap_or(0);
            diff.push_str(&format!(
                "\n@@ -{},{} +{},{} @@",
                number("oldStart"),
                number("oldLines"),
                number("newStart"),
                number("newLines")
            ));
            for line in hunk
                .get("lines")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                diff.push('\n');
                diff.push_str(line);
            }
        }
        (change.additions, change.deletions) = changed_line_counts(&diff);
        change.diff = Some(diff);
    } else if created {
        let content = details
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let added = content.lines().count();
        let mut diff = format!(
            "--- /dev/null\n+++ b/{}\n@@ -0,0 +1,{added} @@",
            change.path
        );
        for line in content.lines() {
            diff.push_str("\n+");
            diff.push_str(line);
        }
        change.additions = Some(added);
        change.diff = Some(diff);
    }
    Some(change)
}

fn changed_line_counts(diff: &str) -> (Option<usize>, Option<usize>) {
    let count = |sign: char, header: &str| {
        diff.lines()
            .filter(|line| line.starts_with(sign) && !line.starts_with(header))
            .count()
    };
    (Some(count('+', "+++")), Some(count('-', "---")))
}

fn codex_call(call_id: String, item: &Value) -> Option<NormalizedToolCall> {
    let mut call = match item.get("type").and_then(Value::as_str)? {
        "command_execution" | "commandExecution" => {
            let raw = text_at(item, &["command"]).unwrap_or_default();
            let command = without_shell_wrapper(&raw).to_string();
            let mut call = NormalizedToolCall::new(
                call_id,
                "shell",
                run_title(&command, "shell"),
                ToolAction::Command {
                    command,
                    cwd: text_at(item, &["cwd"]),
                    exit_code: number_at(item, &["exit_code", "exitCode"]),
                },
            );
            call.input = Some(serde_json::json!({ "command": raw }));
            call.output = text_at(item, &["aggregated_output", "aggregatedOutput"]);
            call
        }
        "file_change" | "fileChange" => {
            let changes: Vec<FileChange> = item
                .get("changes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(codex_file_change)
                .collect();
            NormalizedToolCall::new(
                call_id,
                "apply_patch",
                edit_title(&changes),
                ToolAction::FileEdit { changes },
            )
        }
        "mcp_tool_call" | "mcpToolCall" => {
            let server = text_at(item, &["server"]).unwrap_or_default();
            let tool = text_at(item, &["tool", "name"]).unwrap_or_default();
            let input = item.get("arguments").or_else(|| item.get("input"));
            let (title, action) = server_tool(&server, &tool, input.unwrap_or(&Value::Null));
            let mut call =
                NormalizedToolCall::new(call_id, &format!("mcp__{server}__{tool}"), title, action);
            call.input = input.cloned();
            call.output = item.get("result").and_then(result_text);
            call
        }
        "web_search" | "webSearch" => {
            let query = text_at(item, &["query"]);
            let title = query.as_ref().map_or_else(
                || "Web search".to_string(),
                |query| format!("Search {query}"),
            );
            let url = item
                .get("action")
                .and_then(|action| text_at(action, &["url"]));
            NormalizedToolCall::new(call_id, "web_search", title, ToolAction::Web { url, query })
        }
        "tool_call" | "tool_use" | "function_call" | "custom_tool_call" | "dynamic_tool_call"
        | "dynamicToolCall" => {
            let function = item.get("function").unwrap_or(item);
            let name = text_at(item, &["name", "tool", "toolName"])
                .or_else(|| text_at(function, &["name"]))
                .filter(|name| !is_shown_as_another_item(name))?;
            let input = ["input", "arguments", "args"]
                .iter()
                .find_map(|key| item.get(*key).or_else(|| function.get(*key)))
                .map(|input| match input {
                    Value::String(text) => {
                        serde_json::from_str(text).unwrap_or_else(|_| input.clone())
                    }
                    Value::Null
                    | Value::Bool(_)
                    | Value::Number(_)
                    | Value::Array(_)
                    | Value::Object(_) => input.clone(),
                });
            let (title, action) =
                describe_named_tool(&name, input.as_ref().unwrap_or(&Value::Null));
            let mut call = NormalizedToolCall::new(call_id, &name, title, action);
            call.input = input;
            call.output = ["output", "result"]
                .iter()
                .find_map(|key| item.get(*key).and_then(result_text));
            call
        }
        _ => return None,
    };
    call.error = item
        .get("error")
        .and_then(|error| text_at(error, &["message"]).or_else(|| text_blocks(error)));
    call.duration_ms = number_at(item, &["duration_ms", "durationMs"])
        .and_then(|millis| u64::try_from(millis).ok());
    Some(call)
}

fn result_text(result: &Value) -> Option<String> {
    text_blocks(result.get("content").unwrap_or(result))
}

fn codex_file_change(change: &Value) -> Option<FileChange> {
    let path = text_at(change, &["path"])?;
    let kind = change.get("kind");
    let named = kind
        .and_then(Value::as_str)
        .or_else(|| kind?.get("type")?.as_str());
    let moved_to = kind.and_then(|kind| text_at(kind, &["move_path", "movePath"]));
    let mut found = match (named, moved_to) {
        (_, Some(target)) => {
            let mut renamed = FileChange::new(target, FileChangeKind::Rename);
            renamed.previous_path = Some(path);
            renamed
        }
        (Some("add"), None) => FileChange::new(path, FileChangeKind::Add),
        (Some("delete"), None) => FileChange::new(path, FileChangeKind::Delete),
        (_, None) => FileChange::new(path, FileChangeKind::Modify),
    };
    if let Some(diff) = text_at(change, &["diff"]) {
        (found.additions, found.deletions) = changed_line_counts(&diff);
        found.diff = Some(diff);
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::providers::StreamDialect;
    use crate::providers::live_progress::LiveProgressParser;

    fn tool_calls(dialect: StreamDialect, frames: &[Value]) -> Vec<NormalizedToolCall> {
        let mut parser = LiveProgressParser::new(dialect);
        frames
            .iter()
            .flat_map(|frame| parser.observe_value(frame))
            .filter_map(|event| match event {
                NormalizedProgressEvent::ToolCall(call) => Some(*call),
                NormalizedProgressEvent::TodoList { .. }
                | NormalizedProgressEvent::Subagent { .. } => None,
            })
            .collect()
    }

    fn claude_use(id: &str, name: &str, input: Value) -> Value {
        json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use", "id": id, "name": name, "input": input,
            }] },
        })
    }

    fn claude_result(id: &str, content: Value, is_error: bool, details: Value) -> Value {
        json!({
            "type": "user",
            "tool_use_result": details,
            "message": { "content": [{
                "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error,
            }] },
        })
    }

    fn codex(event: &str, item: Value) -> Value {
        json!({ "type": event, "item": item })
    }

    #[test]
    fn claude_results_decide_how_a_call_ended() {
        for (content, is_error, details, status, exit_code) in [
            (
                "ok",
                false,
                json!({}),
                NormalizedItemStatus::Completed,
                None,
            ),
            (
                "Exit code 3\nboom",
                true,
                json!({}),
                NormalizedItemStatus::Failed,
                Some(3),
            ),
            (
                "Exit code 1\npermission denied",
                true,
                json!({}),
                NormalizedItemStatus::Failed,
                Some(1),
            ),
            (
                "The user doesn't want to proceed with this tool use.",
                true,
                json!({}),
                NormalizedItemStatus::Declined,
                None,
            ),
            (
                "stopped",
                false,
                json!({ "interrupted": true }),
                NormalizedItemStatus::Cancelled,
                None,
            ),
        ] {
            let calls = tool_calls(
                StreamDialect::ClaudeStreamJson,
                &[
                    claude_use("call-1", "Bash", json!({ "command": "./run" })),
                    claude_result("call-1", json!(content), is_error, details),
                ],
            );
            assert_eq!(calls.len(), 2, "{content}");
            assert_eq!(calls[0].status, NormalizedItemStatus::InProgress);
            assert_eq!(calls[1].status, status, "{content}");
            assert_eq!(calls[1].output.as_deref(), Some(content));
            assert_eq!(
                calls[1].action,
                ToolAction::Command {
                    command: "./run".to_string(),
                    cwd: None,
                    exit_code,
                }
            );
        }
    }

    #[test]
    fn claude_edits_carry_the_patch_and_the_line_counts() {
        let calls = tool_calls(
            StreamDialect::ClaudeStreamJson,
            &[
                claude_use("edit-1", "Edit", json!({ "file_path": "/w/a.rs" })),
                claude_result(
                    "edit-1",
                    json!("updated"),
                    false,
                    json!({
                        "filePath": "/w/a.rs",
                        "structuredPatch": [{
                            "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2,
                            "lines": ["-old", "+new", "+more"],
                        }],
                    }),
                ),
                claude_use("write-1", "Write", json!({ "file_path": "/w/b.rs" })),
                claude_result(
                    "write-1",
                    json!("created"),
                    false,
                    json!({ "type": "create", "filePath": "/w/b.rs", "content": "one\ntwo\n" }),
                ),
            ],
        );
        assert_eq!(
            calls[1].action,
            ToolAction::FileEdit {
                changes: vec![FileChange {
                    path: "/w/a.rs".to_string(),
                    change: FileChangeKind::Modify,
                    previous_path: None,
                    diff: Some(
                        "--- a//w/a.rs\n+++ b//w/a.rs\n@@ -1,1 +1,2 @@\n-old\n+new\n+more"
                            .to_string()
                    ),
                    additions: Some(2),
                    deletions: Some(1),
                }],
            }
        );
        assert_eq!(calls[3].title, "Write b.rs");
        assert_eq!(
            calls[3].action,
            ToolAction::FileEdit {
                changes: vec![FileChange {
                    path: "/w/b.rs".to_string(),
                    change: FileChangeKind::Add,
                    previous_path: None,
                    diff: Some(
                        "--- /dev/null\n+++ b//w/b.rs\n@@ -0,0 +1,2 @@\n+one\n+two".to_string()
                    ),
                    additions: Some(2),
                    deletions: None,
                }],
            }
        );
    }

    #[test]
    fn tools_that_already_have_their_own_row_are_left_out() {
        let claude: Vec<Value> = [
            "Agent",
            "Task",
            "TodoWrite",
            "TaskCreate",
            "TaskUpdate",
            "TaskGet",
            "TaskList",
            "AskUserQuestion",
            "ExitPlanMode",
        ]
        .iter()
        .flat_map(|name| {
            [
                claude_use(name, name, json!({ "description": "x", "todos": [] })),
                claude_result(name, json!("ok"), false, json!({})),
            ]
        })
        .collect();
        assert!(tool_calls(StreamDialect::ClaudeStreamJson, &claude).is_empty());

        let codex_items = [
            json!({ "id": "a", "type": "todo_list", "items": [] }),
            json!({ "id": "b", "type": "collab_agent_tool_call", "tool": "spawn_agent" }),
            json!({ "id": "c", "type": "agent_message", "text": "hi" }),
            json!({ "id": "d", "type": "reasoning", "text": "hm" }),
        ]
        .map(|item| codex("item.completed", item));
        assert!(tool_calls(StreamDialect::CodexJsonl, &codex_items).is_empty());
    }

    #[test]
    fn codex_calls_named_like_another_row_are_kept() {
        let names = [
            "Agent",
            "Task",
            "TodoWrite",
            "TaskCreate",
            "TaskUpdate",
            "TaskGet",
            "TaskList",
            "AskUserQuestion",
            "ExitPlanMode",
        ];
        let items = names
            .map(|name| json!({ "id": name, "type": "function_call", "name": name }))
            .map(|item| codex("item.completed", item));
        let calls = tool_calls(StreamDialect::CodexJsonl, &items);
        let kept: Vec<&str> = calls.iter().map(|call| call.tool_name.as_str()).collect();
        assert_eq!(kept, names);
    }

    #[test]
    fn a_failed_call_is_declined_only_when_the_user_refused() {
        for (content, status) in [
            (
                "EACCES: permission denied, open '/etc/shadow'",
                NormalizedItemStatus::Failed,
            ),
            (
                "Request failed with status code 403 Access Denied",
                NormalizedItemStatus::Failed,
            ),
            (
                "The server rejected the request",
                NormalizedItemStatus::Failed,
            ),
            (
                "The user doesn't want to proceed with this tool use. The tool use was rejected",
                NormalizedItemStatus::Declined,
            ),
            ("Tool call denied by user", NormalizedItemStatus::Declined),
        ] {
            let calls = tool_calls(
                StreamDialect::ClaudeStreamJson,
                &[
                    claude_use("call-1", "Read", json!({ "file_path": "/w/a" })),
                    claude_result("call-1", json!(content), true, json!({})),
                ],
            );
            assert_eq!(calls[1].status, status, "{content}");
        }
    }

    #[test]
    fn codex_items_become_the_matching_kind() {
        let calls = tool_calls(
            StreamDialect::CodexJsonl,
            &[
                codex(
                    "item.completed",
                    json!({
                        "id": "1", "type": "command_execution", "status": "completed",
                        "command": "/bin/zsh -lc 'ls -la'", "aggregated_output": "x", "exit_code": 2,
                    }),
                ),
                codex(
                    "item.completed",
                    json!({
                        "id": "2", "type": "file_change", "status": "completed",
                        "changes": [
                            { "path": "a", "kind": "add", "diff": "+x" },
                            { "path": "b", "kind": { "type": "update", "move_path": "c" } },
                        ],
                    }),
                ),
                codex(
                    "item.completed",
                    json!({
                        "id": "3", "type": "mcp_tool_call", "status": "failed",
                        "server": "docs", "tool": "find", "arguments": { "q": 1 },
                        "error": { "message": "no such page" },
                    }),
                ),
                codex(
                    "item.completed",
                    json!({ "id": "4", "type": "web_search", "query": "rust" }),
                ),
                codex(
                    "item.completed",
                    json!({
                        "id": "5", "type": "command_execution", "status": "declined",
                        "command": "rm x",
                    }),
                ),
            ],
        );
        let ended: Vec<(&str, NormalizedItemStatus)> = calls
            .iter()
            .map(|call| (call.title.as_str(), call.status))
            .collect();
        assert_eq!(
            ended,
            [
                ("Run ls -la", NormalizedItemStatus::Failed),
                ("Edit 2 files", NormalizedItemStatus::Completed),
                ("docs: find", NormalizedItemStatus::Failed),
                ("Search rust", NormalizedItemStatus::Completed),
                ("Run rm x", NormalizedItemStatus::Declined),
            ]
        );
        let ToolAction::FileEdit { changes } = &calls[1].action else {
            panic!("expected a file edit: {:?}", calls[1]);
        };
        assert_eq!(changes[0].change, FileChangeKind::Add);
        assert_eq!(changes[0].additions, Some(1));
        assert_eq!(changes[1].path, "c");
        assert_eq!(changes[1].change, FileChangeKind::Rename);
        assert_eq!(changes[1].previous_path.as_deref(), Some("b"));
        assert_eq!(calls[2].error.as_deref(), Some("no such page"));
    }

    #[test]
    fn codex_output_pieces_add_up_and_keep_only_the_recent_part() {
        let piece = |text: &str| {
            json!({
                "method": "item/commandExecution/outputDelta",
                "params": { "itemId": "1", "delta": text },
            })
        };
        let start = codex(
            "item.started",
            json!({ "id": "1", "type": "command_execution", "command": "x", "status": "in_progress" }),
        );
        let end = codex(
            "item.completed",
            json!({ "id": "1", "type": "command_execution", "command": "x", "status": "completed", "exit_code": 0 }),
        );
        let calls = tool_calls(
            StreamDialect::CodexJsonl,
            &[
                piece("before the call\n"),
                start.clone(),
                piece("one\ntw"),
                piece("o"),
                piece(" more\n"),
                end.clone(),
            ],
        );
        let outputs: Vec<Option<&str>> = calls.iter().map(|call| call.output.as_deref()).collect();
        assert_eq!(
            outputs,
            [
                None,
                Some("one\ntw"),
                Some("one\ntwo more\n"),
                Some("one\ntwo more\n"),
            ]
        );

        let line = "가나다라 0123456789\n";
        let block = line.repeat(20_000);
        let calls = tool_calls(
            StreamDialect::CodexJsonl,
            &[
                start.clone(),
                piece(&block),
                piece(&block),
                piece(&block),
                end.clone(),
            ],
        );
        let last = calls.last().expect("ended call");
        let kept = last.output.as_deref().expect("kept output");
        assert!(kept.len() <= MAX_KEPT_RUNNING_OUTPUT_BYTES);
        assert!(kept.starts_with(line) && kept.ends_with(line));
        assert_eq!(kept.len() + last.dropped_output_bytes, block.len() * 3);

        let wide = format!("{}\nlast\n", "z".repeat(1_100_000));
        let calls = tool_calls(StreamDialect::CodexJsonl, &[start, piece(&wide), end]);
        let last = calls.last().expect("ended call");
        let kept = last.output.as_deref().expect("kept output");
        assert!(kept.len() >= MAX_KEPT_RUNNING_OUTPUT_BYTES / 4);
        assert_eq!(kept.len() + last.dropped_output_bytes, wide.len());
    }
}
