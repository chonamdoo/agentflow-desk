use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::live_progress::{
    NormalizedItemStatus, NormalizedProgressEvent, parse_todo_entries, value_to_id,
};

const STEPS_TOOL: &str = "update_steps";

pub(crate) struct AcpTodoReader {
    tx: UnboundedSender<NormalizedProgressEvent>,
    steps_call: Option<String>,
}

impl AcpTodoReader {
    pub(crate) fn new(tx: UnboundedSender<NormalizedProgressEvent>) -> Self {
        Self {
            tx,
            steps_call: None,
        }
    }

    pub(crate) fn observe(&mut self, update: &Value) {
        let Some(steps) = self.steps_in(update) else {
            return;
        };
        let kept: Vec<&Value> = steps
            .iter()
            .filter(|step| step.get("status").and_then(Value::as_str) != Some("skipped"))
            .collect();
        let todos = parse_todo_entries(kept.iter().copied());
        if todos.is_empty() && !kept.is_empty() {
            return;
        }
        let _ = self.tx.send(NormalizedProgressEvent::TodoList {
            provider_item_id: None,
            status: NormalizedItemStatus::InProgress,
            todos,
        });
    }

    fn steps_in<'a>(&mut self, update: &'a Value) -> Option<&'a Vec<Value>> {
        let text = |key: &str| update.get(key).and_then(Value::as_str);
        match text("sessionUpdate")? {
            "plan" => update.get("entries")?.as_array(),
            "tool_call" | "tool_call_update" => {
                let call = update.get("toolCallId").and_then(value_to_id);
                if text("name")
                    .or_else(|| text("title"))
                    .is_some_and(|label| label.split_whitespace().any(|word| word == STEPS_TOOL))
                {
                    self.steps_call = call;
                } else if call.is_none() || call != self.steps_call {
                    return None;
                }
                if text("status") == Some("failed") {
                    return None;
                }
                update.pointer("/rawInput/steps")?.as_array()
            }
            _ => None,
        }
    }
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
                NormalizedProgressEvent::Subagent { .. } => panic!("expected a to-do list"),
            })
            .collect()
    }

    fn steps_call(id: &str, steps: Value) -> Value {
        json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "name": STEPS_TOOL,
            "title": format!("Run {STEPS_TOOL}"),
            "status": "in_progress",
            "rawInput": { "steps": steps },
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
            lists(&[steps_call(
                "call-1",
                json!([
                    { "title": "Inspect code", "status": "done" },
                    { "title": "Ask about scope", "status": "skipped" },
                    { "title": "Fix it", "status": "failed" },
                    { "title": "Run tests", "status": "in_progress" },
                    { "title": "Write notes", "status": "pending" },
                ]),
            )]),
            [json!([
                { "text": "Inspect code", "status": "completed" },
                { "text": "Fix it", "status": "pending" },
                { "text": "Run tests", "status": "in_progress" },
                { "text": "Write notes", "status": "pending" },
            ])]
        );
        assert_eq!(
            lists(&[steps_call(
                "call-1",
                json!([{ "title": "Ask about scope", "status": "skipped" }]),
            )]),
            [json!([])]
        );
    }

    #[test]
    fn a_later_update_of_the_same_call_is_read_without_a_name() {
        let steps = json!([{ "title": "Fix it", "status": "done" }]);
        let later = |id: &str, status: &str| {
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": status,
                "rawInput": { "steps": steps },
            })
        };
        let named = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call-1",
            "title": format!("Run {STEPS_TOOL}"),
            "status": "pending",
        });
        assert_eq!(
            lists(&[
                named,
                later("call-2", "in_progress"),
                later("call-1", "failed"),
                later("call-1", "in_progress"),
                json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "call-1",
                    "status": "completed",
                }),
            ]),
            [json!([{ "text": "Fix it", "status": "completed" }])]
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
                    "title": format!("Explain {STEPS_TOOL}"),
                    "rawInput": { "steps": steps },
                }),
                json!({
                    "sessionUpdate": "tool_call",
                    "title": "Cook",
                    "rawInput": { "steps": steps },
                }),
                json!({ "sessionUpdate": "plan" }),
                json!({ "sessionUpdate": "plan", "entries": "none" }),
                json!({ "sessionUpdate": "plan", "entries": [1, { "status": "pending" }] }),
                steps_call("call-2", json!({ "title": "not a list" })),
                json!({ "entries": [{ "content": "No kind", "status": "pending" }] }),
            ]),
            Vec::<Value>::new()
        );
    }
}
