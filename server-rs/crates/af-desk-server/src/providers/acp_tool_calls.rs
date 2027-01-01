use std::collections::HashMap;

use serde_json::{Map, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::agy_acp::finished_exit_code;

use super::acp_todos::is_steps_tool;
use super::live_progress::{
    NormalizedItemStatus, NormalizedProgressEvent, parse_item_status_for_event, value_to_id,
};
use super::tool_calls::{
    FileChange, FileChangeKind, NormalizedToolCall, ToolAction, describe_named_tool, edit_title,
    file_name, join_blocks, run_title, server_tool, text_at, text_blocks,
};

struct TrackedCall {
    merged: Value,
    todo_merge: bool,
}

pub struct AcpToolCallReader {
    tx: UnboundedSender<NormalizedProgressEvent>,
    calls: HashMap<String, Option<TrackedCall>>,
}

impl AcpToolCallReader {
    pub fn new(tx: UnboundedSender<NormalizedProgressEvent>) -> Self {
        Self {
            tx,
            calls: HashMap::new(),
        }
    }

    pub fn observe(&mut self, update: &Value, shown_as_another_item: bool) {
        if !matches!(
            update.get("sessionUpdate").and_then(Value::as_str),
            Some("tool_call" | "tool_call_update")
        ) {
            return;
        }
        let Some(call_id) = update.get("toolCallId").and_then(value_to_id) else {
            return;
        };
        let known = self.calls.entry(call_id.clone()).or_insert_with(|| {
            Some(TrackedCall {
                merged: Value::Object(Map::new()),
                todo_merge: false,
            })
        });
        let merge_update = update.pointer("/rawInput/merge").and_then(Value::as_bool) == Some(true);
        if let Some(tracked) = known.as_mut()
            && merge_update
        {
            tracked.todo_merge = true;
        }
        let keep_todo_merge = known.as_ref().is_some_and(|tracked| tracked.todo_merge);
        if shown_as_another_item || (!keep_todo_merge && is_steps_tool(update)) {
            *known = None;
        }
        let Some(tracked) = known else {
            return;
        };
        merge_known_fields(&mut tracked.merged, update);
        let Some(call) = read_call(call_id, &tracked.merged) else {
            return;
        };
        if call.status.is_terminal() {
            *known = None;
        }
        let _ = self
            .tx
            .send(NormalizedProgressEvent::ToolCall(Box::new(call)));
    }
}

fn merge_known_fields(merged: &mut Value, update: &Value) {
    let (Some(merged), Some(update)) = (merged.as_object_mut(), update.as_object()) else {
        return;
    };
    for (key, value) in update {
        if value.is_null() {
            continue;
        }
        if key == "_meta"
            && let Some(Value::Object(earlier)) = merged.get_mut(key)
            && let Some(added) = value.as_object()
        {
            earlier.extend(added.clone());
            continue;
        }
        merged.insert(key.clone(), value.clone());
    }
}

fn read_call(call_id: String, merged: &Value) -> Option<NormalizedToolCall> {
    let title = text_at(merged, &["title"]);
    let name = text_at(merged, &["name"]);
    let kind = text_at(merged, &["kind"]);
    if title.is_none() && name.is_none() && kind.is_none() {
        return None;
    }
    let tool_name = name
        .clone()
        .or_else(|| {
            reported_server_tool(merged).map(|(server, tool)| format!("mcp__{server}__{tool}"))
        })
        .or_else(|| kind.clone())
        .unwrap_or_else(|| "tool".to_string());
    let (own_title, action) = read_action(kind.as_deref(), name.as_deref(), title, merged);
    let mut call = NormalizedToolCall::new(call_id, &tool_name, own_title, action);
    call.input = merged.get("rawInput").cloned();
    call.output = output_text(merged);
    let status = merged.get("status").and_then(Value::as_str);
    call.end_with(match finished_exit_code(status, merged) {
        Some(code) if code < 0 => NormalizedItemStatus::Failed,
        _ => parse_item_status_for_event("", status),
    });
    Some(call)
}

fn read_action(
    kind: Option<&str>,
    name: Option<&str>,
    title: Option<String>,
    merged: &Value,
) -> (String, ToolAction) {
    let input = merged.get("rawInput").unwrap_or(&Value::Null);
    match kind {
        Some("execute") => {
            let shown = title
                .as_deref()
                .map(str::trim)
                .map(|title| {
                    title
                        .strip_prefix('`')
                        .and_then(|rest| rest.strip_suffix('`'))
                        .unwrap_or(title)
                })
                .unwrap_or_default();
            let command = command_text(input).unwrap_or_else(|| shown.to_string());
            let repeats_command =
                shown.is_empty() || shown.strip_prefix("Run ").unwrap_or(shown) == command;
            (
                if repeats_command {
                    run_title(&command, "Command")
                } else {
                    shown.to_string()
                },
                ToolAction::Command {
                    command,
                    cwd: text_at(input, &["cwd", "workdir", "Cwd"]),
                    exit_code: finished_exit_code(merged["status"].as_str(), merged)
                        .filter(|code| *code >= 0),
                },
            )
        }
        Some(kind @ ("edit" | "delete" | "move")) => {
            let changes = file_changes(kind, input, merged);
            (
                title.unwrap_or_else(|| edit_title(&changes)),
                ToolAction::FileEdit { changes },
            )
        }
        Some("read") => {
            let path = named_paths(input, merged)
                .into_iter()
                .next()
                .unwrap_or_default();
            (
                title.unwrap_or_else(|| format!("Read {}", file_name(&path))),
                ToolAction::FileRead {
                    path,
                    start_line: merged
                        .pointer("/locations/0/line")
                        .and_then(Value::as_u64)
                        .filter(|line| *line > 0),
                    end_line: None,
                },
            )
        }
        Some("search") => {
            let query = text_at(input, &["pattern", "query", "glob"])
                .or_else(|| title.clone())
                .unwrap_or_default();
            (
                title.unwrap_or_else(|| format!("Search {query}")),
                ToolAction::Search {
                    query,
                    path: text_at(input, &["path"]),
                },
            )
        }
        Some("fetch") => {
            let url = text_at(input, &["url"]);
            let query = text_at(input, &["query"]);
            let own_title = title.unwrap_or_else(|| match (&url, &query) {
                (Some(url), _) => format!("Fetch {url}"),
                (None, Some(query)) => format!("Search {query}"),
                (None, None) => "Web search".to_string(),
            });
            (own_title, ToolAction::Web { url, query })
        }
        _ => {
            if let Some((server, tool)) = reported_server_tool(merged) {
                return server_tool(server, tool, input);
            }
            let (named_title, action) =
                describe_named_tool(name.or(title.as_deref()).or(kind).unwrap_or("tool"), input);
            (title.unwrap_or(named_title), action)
        }
    }
}

fn reported_server_tool(merged: &Value) -> Option<(&str, &str)> {
    let meta = merged.get("_meta")?;
    if meta.get("is_mcp_tool_call").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    meta.pointer("/mcp/server")
        .and_then(Value::as_str)
        .zip(meta.pointer("/mcp/tool").and_then(Value::as_str))
}

fn command_text(input: &Value) -> Option<String> {
    if let Some(words) = input.get("command").and_then(Value::as_array) {
        let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
        return (!words.is_empty()).then(|| words.join(" "));
    }
    text_at(
        input,
        &[
            "command",
            "cmd",
            "script",
            "CommandLine",
            "command_line",
            "commandLine",
        ],
    )
}

fn named_paths(input: &Value, merged: &Value) -> Vec<String> {
    let listed = |key: &str| {
        merged
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| text_at(entry, &["path"]))
    };
    let mut paths: Vec<String> = Vec::new();
    for path in listed("locations").chain(listed("content")).chain(
        [
            "path",
            "file_path",
            "filePath",
            "target",
            "destination",
            "source",
        ]
        .iter()
        .filter_map(|key| text_at(input, &[*key])),
    ) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

fn file_changes(kind: &str, input: &Value, merged: &Value) -> Vec<FileChange> {
    let diffs: Vec<FileChange> = merged
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("type").and_then(Value::as_str) == Some("diff"))
        .filter_map(|entry| {
            let path = text_at(entry, &["path"])?;
            let is_new = entry.get("oldText").is_none_or(Value::is_null);
            let mut change = FileChange::new(
                path,
                match (kind, is_new) {
                    ("delete", _) => FileChangeKind::Delete,
                    (_, true) => FileChangeKind::Add,
                    (_, false) => FileChangeKind::Modify,
                },
            );
            if is_new {
                change.additions = entry
                    .get("newText")
                    .and_then(Value::as_str)
                    .map(|text| text.lines().count());
            }
            Some(change)
        })
        .collect();
    if !diffs.is_empty() {
        return diffs;
    }
    let change = match kind {
        "delete" => FileChangeKind::Delete,
        "move" => FileChangeKind::Rename,
        _ => FileChangeKind::Modify,
    };
    named_paths(input, merged)
        .into_iter()
        .map(|path| FileChange::new(path, change))
        .collect()
}

fn output_text(merged: &Value) -> Option<String> {
    let shown: Vec<String> = merged
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("type").and_then(Value::as_str) == Some("content"))
        .filter_map(|entry| entry.get("content").and_then(text_blocks))
        .collect();
    if !shown.is_empty() {
        return Some(join_blocks(shown.iter().map(String::as_str)));
    }
    let raw = merged.get("rawOutput")?;
    if let Some(text) = raw.as_str() {
        return (!text.is_empty()).then(|| text.to_string());
    }
    let parts: Vec<String> = [
        text_at(raw, &["output", "stdout", "content", "text"]),
        text_at(raw, &["stderr"]),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::sync::mpsc::unbounded_channel;

    use super::super::live_progress::NormalizedItemStatus;
    use super::*;

    fn read(updates: &[(Value, bool)]) -> Vec<NormalizedToolCall> {
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpToolCallReader::new(tx);
        for (update, shown_as_another_item) in updates {
            reader.observe(update, *shown_as_another_item);
        }
        let mut calls = Vec::new();
        while let Ok(event) = rx.try_recv() {
            match event {
                NormalizedProgressEvent::ToolCall(call) => calls.push(*call),
                NormalizedProgressEvent::TodoList { .. }
                | NormalizedProgressEvent::TodoPlanChange(_)
                | NormalizedProgressEvent::Subagent { .. } => panic!("expected a tool call"),
            }
        }
        calls
    }

    fn start(id: &str, kind: &str, title: &str, input: Value) -> (Value, bool) {
        (
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": title,
                "kind": kind,
                "status": "pending",
                "rawInput": input,
            }),
            false,
        )
    }

    fn end(id: &str, status: &str, more: Value) -> (Value, bool) {
        let mut update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": status,
            "title": null,
        });
        for (key, value) in more.as_object().expect("fields") {
            update[key.as_str()] = value.clone();
        }
        (update, false)
    }

    #[test]
    fn a_later_update_keeps_what_an_earlier_one_said() {
        let calls = read(&[
            start(
                "1",
                "execute",
                "`./run`",
                json!({ "command": "./run", "cwd": "/w/sub" }),
            ),
            end(
                "1",
                "in_progress",
                json!({ "_meta": { "a": 1 }, "rawOutput": { "exit_code": 0 } }),
            ),
            end(
                "1",
                "completed",
                json!({ "rawOutput": { "exitCode": 4, "stdout": "out", "stderr": "err" } }),
            ),
            end("1", "completed", json!({})),
        ]);
        assert_eq!(calls.len(), 3);
        assert!(matches!(
            calls[1].action,
            ToolAction::Command {
                exit_code: None,
                ..
            }
        ));
        let last = &calls[2];
        assert_eq!(last.status, NormalizedItemStatus::Failed);
        assert_eq!(last.title, "Run ./run");
        assert_eq!(last.output.as_deref(), Some("out\nerr"));
        assert_eq!(
            last.action,
            ToolAction::Command {
                command: "./run".to_string(),
                cwd: Some("/w/sub".to_string()),
                exit_code: Some(4),
            }
        );
    }

    #[test]
    fn command_without_a_real_exit_code_still_failed() {
        let calls = read(&[
            start("1", "execute", "Execute `run`", json!({ "command": "run" })),
            end(
                "1",
                "completed",
                json!({ "rawOutput": { "exit_code": -1 } }),
            ),
        ]);
        let last = calls.last().expect("call");
        assert_eq!(last.status, NormalizedItemStatus::Failed);
        assert_eq!(last.title, "Execute `run`");
        assert!(matches!(
            last.action,
            ToolAction::Command {
                exit_code: None,
                ..
            }
        ));
    }

    #[test]
    fn each_acp_kind_becomes_the_matching_kind() {
        let calls = read(&[
            start("1", "read", "Read a.rs", json!({ "path": "a.rs" })),
            start("2", "search", "Search code", json!({ "query": "needle" })),
            start("3", "fetch", "Fetch", json!({ "url": "https://x.invalid" })),
            start("4", "other", "mystery", json!({ "a": 1 })),
            end(
                "5",
                "completed",
                json!({
                    "kind": "edit",
                    "content": [{ "type": "diff", "path": "b.rs", "newText": "one\ntwo\n" }],
                }),
            ),
            end("6", "completed", json!({})),
        ]);
        let actions: Vec<&ToolAction> = calls.iter().map(|call| &call.action).collect();
        let mut added = FileChange::new("b.rs".to_string(), FileChangeKind::Add);
        added.additions = Some(2);
        assert_eq!(
            actions,
            [
                &ToolAction::FileRead {
                    path: "a.rs".to_string(),
                    start_line: None,
                    end_line: None,
                },
                &ToolAction::Search {
                    query: "needle".to_string(),
                    path: None,
                },
                &ToolAction::Web {
                    url: Some("https://x.invalid".to_string()),
                    query: None,
                },
                &ToolAction::Other,
                &ToolAction::FileEdit {
                    changes: vec![added],
                },
            ]
        );
        assert_eq!(calls[4].title, "Edit b.rs");
    }

    #[test]
    fn calls_shown_elsewhere_stay_out_even_in_later_updates() {
        let mut question = start("1", "other", "Ask", json!({}));
        question.1 = true;
        let mut steps = start("2", "other", "Run update_steps", json!({}));
        steps.0["name"] = json!("update_steps");
        let calls = read(&[
            question,
            end("1", "completed", json!({ "title": "Ask" })),
            steps,
            end("2", "completed", json!({ "title": "Steps" })),
            (json!({ "sessionUpdate": "plan", "entries": [] }), false),
        ]);
        assert!(calls.is_empty(), "{calls:?}");
    }

    #[test]
    fn a_name_that_makes_no_other_row_still_gets_one() {
        for name in ["Agent", "Task", "TaskList", "TodoWrite", "ExitPlanMode"] {
            let mut named = start("1", "other", "Look around", json!({}));
            named.0["name"] = json!(name);
            let calls = read(&[named, end("1", "completed", json!({}))]);
            assert_eq!(calls.len(), 2, "{name}");
            assert_eq!(calls[1].tool_name, name, "{name}");
        }
    }

    #[test]
    fn merge_todo_write_stays_visible_when_completed_update_omits_raw_input() {
        let opened = start(
            "tw-merge-1",
            "other",
            "todo_write",
            json!({
                "merge": true,
                "todos": [{ "id": "1", "content": "Partial", "status": "in_progress" }],
            }),
        );
        let done_without_merge = end(
            "tw-merge-1",
            "completed",
            json!({
                "title": "todo_write",
                "rawInput": { "todos": [{ "id": "1", "content": "Partial", "status": "completed" }] },
            }),
        );
        let opened_empty_end = start(
            "tw-merge-2",
            "other",
            "todo_write",
            json!({
                "merge": true,
                "todos": [{ "id": "2", "content": "Partial 2", "status": "in_progress" }],
            }),
        );
        let done_without_input = end("tw-merge-2", "completed", json!({ "title": "todo_write" }));

        let calls = read(&[
            opened,
            done_without_merge,
            opened_empty_end,
            done_without_input,
        ]);
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert_eq!(calls[0].call_id, "tw-merge-1");
        assert_eq!(calls[1].call_id, "tw-merge-1");
        assert_eq!(calls[1].status, NormalizedItemStatus::Completed);
        assert_eq!(calls[2].call_id, "tw-merge-2");
        assert_eq!(calls[3].call_id, "tw-merge-2");
        assert_eq!(calls[3].status, NormalizedItemStatus::Completed);
    }
}
