use std::collections::HashMap;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::live_progress::{
    NormalizedItemStatus, NormalizedProgressEvent, NormalizedTodoEntry,
    parse_item_status_for_event, parse_todo_entries, value_to_id,
};

const STEPS_TOOL: &str = "update_steps";
const MAX_OPEN_CALLS: usize = 32;

pub(crate) struct AcpTodoReader {
    tx: UnboundedSender<NormalizedProgressEvent>,
    open_calls: HashMap<String, Option<Vec<NormalizedTodoEntry>>>,
}

impl AcpTodoReader {
    pub(crate) fn new(tx: UnboundedSender<NormalizedProgressEvent>) -> Self {
        Self {
            tx,
            open_calls: HashMap::new(),
        }
    }

    pub(crate) fn observe(&mut self, update: &Value) {
        let todos = match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("plan") => update.get("entries").and_then(read_steps),
            Some("tool_call" | "tool_call_update") => self.steps_of_succeeded_call(update),
            _ => None,
        };
        if let Some(todos) = todos {
            let _ = self.tx.send(NormalizedProgressEvent::TodoList {
                provider_item_id: None,
                status: NormalizedItemStatus::InProgress,
                todos,
            });
        }
    }

    fn steps_of_succeeded_call(&mut self, update: &Value) -> Option<Vec<NormalizedTodoEntry>> {
        let call = update.get("toolCallId").and_then(value_to_id)?;
        if !self.open_calls.contains_key(&call)
            && (!is_steps_tool(update) || self.open_calls.len() >= MAX_OPEN_CALLS)
        {
            return None;
        }
        let steps = self.open_calls.entry(call.clone()).or_default();
        if let Some(read) = update.pointer("/rawInput/steps").and_then(read_steps) {
            *steps = Some(read);
        }
        let status = update.get("status").and_then(Value::as_str);
        if status.is_none_or(is_still_open) {
            return None;
        }
        let ended = self.open_calls.remove(&call)?;
        if parse_item_status_for_event("", status) == NormalizedItemStatus::Completed {
            ended
        } else {
            None
        }
    }
}

fn is_still_open(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "pending" | "starting" | "in_progress" | "inprogress" | "running"
    )
}

pub(super) fn is_steps_tool(update: &Value) -> bool {
    let text = |key: &str| update.get(key).and_then(Value::as_str).map(str::trim);
    match text("name") {
        Some(name) => name == STEPS_TOOL,
        None => text("title")
            .is_some_and(|title| title.strip_prefix("Run ").unwrap_or(title) == STEPS_TOOL),
    }
}

fn read_steps(steps: &Value) -> Option<Vec<NormalizedTodoEntry>> {
    let kept: Vec<&Value> = steps
        .as_array()?
        .iter()
        .filter(|step| {
            !step
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|status| status.trim().eq_ignore_ascii_case("skipped"))
        })
        .collect();
    let todos = parse_todo_entries(kept.iter().copied());
    (kept.is_empty() || !todos.is_empty()).then_some(todos)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;

    fn lists(updates: &[Value]) -> Vec<Value> {
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpTodoReader::new(tx);
        for update in updates {
            reader.observe(update);
        }
        drop(reader);
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|event| match event {
                NormalizedProgressEvent::TodoList {
                    provider_item_id,
                    status,
                    todos,
                } => {
                    assert_eq!(provider_item_id, None);
                    assert_eq!(status, NormalizedItemStatus::InProgress);
                    Value::Array(todos.iter().map(|todo| todo.to_wire_json()).collect())
                }
                NormalizedProgressEvent::Subagent { .. } | NormalizedProgressEvent::ToolCall(_) => {
                    panic!("expected a to-do list")
                }
            })
            .collect()
    }

    fn steps_call(id: &str, steps: Value) -> Value {
        json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "name": STEPS_TOOL,
            "title": format!("Run {STEPS_TOOL}"),
            "status": "pending",
            "rawInput": { "steps": steps },
        })
    }

    fn ended(id: &str, status: &str) -> Value {
        json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": status,
        })
    }

    #[test]
    fn a_standard_plan_replaces_the_whole_list() {
        let plan = |second: &str| {
            json!({
                "sessionUpdate": "plan",
                "entries": [
                    { "content": "Inspect code", "priority": "high", "status": "completed" },
                    { "content": "Fix it", "priority": "medium", "status": second },
                ],
            })
        };
        assert_eq!(
            lists(&[plan("pending"), plan("in_progress")]),
            [
                json!([
                    { "text": "Inspect code", "status": "completed" },
                    { "text": "Fix it", "status": "pending" },
                ]),
                json!([
                    { "text": "Inspect code", "status": "completed" },
                    { "text": "Fix it", "status": "in_progress" },
                ]),
            ]
        );
    }

    #[test]
    fn skipped_steps_leave_the_list_and_failed_steps_stay_to_do() {
        assert_eq!(
            lists(&[
                steps_call(
                    "call-1",
                    json!([
                        { "title": "Inspect code", "status": "done" },
                        { "title": "Ask about scope", "status": "skipped" },
                        { "title": "Ask about names", "status": " SKIPPED " },
                        { "title": "Fix it", "status": "failed" },
                        { "title": "Run tests", "status": "in_progress" },
                        { "title": "Write notes", "status": "pending" },
                    ]),
                ),
                ended("call-1", "completed"),
            ]),
            [json!([
                { "text": "Inspect code", "status": "completed" },
                { "text": "Fix it", "status": "pending" },
                { "text": "Run tests", "status": "in_progress" },
                { "text": "Write notes", "status": "pending" },
            ])]
        );
        assert_eq!(
            lists(&[
                steps_call(
                    "call-1",
                    json!([{ "title": "Ask about scope", "status": "skipped" }]),
                ),
                ended("call-1", "completed"),
            ]),
            [json!([])]
        );
    }

    #[test]
    fn a_call_counts_only_after_it_succeeds() {
        let steps = |text: &str| json!([{ "title": text, "status": "in_progress" }]);
        for refused in [
            "failed",
            "cancelled",
            "declined",
            "FAILED",
            "rejected",
            "aborted",
            "never seen before",
        ] {
            assert_eq!(
                lists(&[
                    steps_call("call-1", steps("Kept")),
                    ended("call-1", "completed"),
                    steps_call("call-2", steps("Refused")),
                    ended("call-2", "in_progress"),
                    ended("call-2", refused),
                    ended("call-2", "completed"),
                ]),
                [json!([{ "text": "Kept", "status": "in_progress" }])],
                "{refused}"
            );
        }
        assert_eq!(
            lists(&[
                steps_call("call-1", steps("Refused")),
                ended("call-1", "failed"),
                ended("call-1", "completed"),
            ]),
            Vec::<Value>::new()
        );
    }

    #[test]
    fn calls_that_ended_badly_leave_room_for_later_calls() {
        let mut updates = Vec::new();
        for index in 0..=MAX_OPEN_CALLS {
            let id = format!("call-{index}");
            updates.push(steps_call(
                &id,
                json!([{ "title": "Refused", "status": "pending" }]),
            ));
            updates.push(ended(&id, "rejected"));
        }
        updates.push(steps_call(
            "last",
            json!([{ "title": "Kept", "status": "pending" }]),
        ));
        updates.push(ended("last", " Completed "));
        assert_eq!(
            lists(&updates),
            [json!([{ "text": "Kept", "status": "pending" }])]
        );
    }

    #[test]
    fn overlapping_calls_are_read_from_later_updates_without_a_name() {
        let named = |id: &str| {
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": format!("Run {STEPS_TOOL}"),
                "status": "pending",
            })
        };
        let filled = |id: &str, text: &str| {
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": "in_progress",
                "rawInput": { "steps": [{ "title": text, "status": "done" }] },
            })
        };
        assert_eq!(
            lists(&[
                named("call-1"),
                named("call-2"),
                filled("call-1", "First"),
                filled("call-2", "Second"),
                filled("call-3", "Unknown call"),
                ended("call-1", "completed"),
                ended("call-3", "completed"),
                ended("call-2", "completed"),
            ]),
            [
                json!([{ "text": "First", "status": "completed" }]),
                json!([{ "text": "Second", "status": "completed" }]),
            ]
        );
    }

    #[test]
    fn other_signals_make_no_list() {
        let steps = json!([{ "title": "Boil water", "status": "pending" }]);
        assert_eq!(
            lists(&[
                json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "1. Inspect\n2. Fix\n3. Test" },
                }),
                json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": "call-1",
                    "name": "mcp__kitchen__cook",
                    "title": format!("Run {STEPS_TOOL}"),
                    "status": "completed",
                    "rawInput": { "steps": steps },
                }),
                json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": "call-3",
                    "title": format!("Explain {STEPS_TOOL}"),
                    "status": "completed",
                    "rawInput": { "steps": steps },
                }),
                json!({
                    "sessionUpdate": "tool_call",
                    "title": format!("Run {STEPS_TOOL}"),
                    "status": "completed",
                    "rawInput": { "steps": steps },
                }),
                json!({ "sessionUpdate": "plan" }),
                json!({ "sessionUpdate": "plan", "entries": "none" }),
                json!({ "sessionUpdate": "plan", "entries": [1, { "status": "pending" }] }),
                steps_call("call-2", json!({ "title": "not a list" })),
                ended("call-2", "completed"),
                json!({ "entries": [{ "content": "No kind", "status": "pending" }] }),
            ]),
            Vec::<Value>::new()
        );
    }
}
