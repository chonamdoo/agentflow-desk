use std::collections::HashMap;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::live_progress::{
    NormalizedItemStatus, NormalizedProgressEvent, NormalizedTodoPlanChange, NormalizedTodoStatus,
    ParsedTodoBatch, extract_todo_source_cursor, parse_item_status_for_event,
    parse_todo_entries_with_completeness, value_to_id,
};

const STEPS_TOOL: &str = "update_steps";
const TODO_WRITE_TOOL: &str = "todo_write";
const MAX_OPEN_CALLS: usize = 32;

struct OpenStepCall {
    batch: Option<ParsedTodoBatch>,
    source_cursor: Option<String>,
    is_todo_write: bool,
    merge_patch: bool,
}

pub(crate) struct AcpTodoReader {
    tx: UnboundedSender<NormalizedProgressEvent>,
    open_calls: HashMap<String, OpenStepCall>,
    todo_write_fallback_enabled: bool,
    last_emitted_content: Option<Vec<(String, NormalizedTodoStatus)>>,
}

impl AcpTodoReader {
    pub(crate) fn new(tx: UnboundedSender<NormalizedProgressEvent>) -> Self {
        Self::with_todo_write_fallback(tx, !crate::mcp_schema_compat::is_class_b_off())
    }

    pub(crate) fn with_todo_write_fallback(
        tx: UnboundedSender<NormalizedProgressEvent>,
        todo_write_fallback_enabled: bool,
    ) -> Self {
        Self {
            tx,
            open_calls: HashMap::new(),
            todo_write_fallback_enabled,
            last_emitted_content: None,
        }
    }

    pub(crate) fn observe(&mut self, update: &Value) {
        if let Some(change) = self.observe_inner(update) {
            let _ = self
                .tx
                .send(NormalizedProgressEvent::TodoPlanChange(Box::new(change)));
        }
    }

    #[cfg(test)]
    pub(crate) fn observe_with_plan_change(
        &mut self,
        update: &Value,
    ) -> Option<NormalizedTodoPlanChange> {
        self.observe_inner(update)
    }

    fn observe_inner(&mut self, update: &Value) -> Option<NormalizedTodoPlanChange> {
        if is_replay_update(update) {
            return None;
        }
        let (batch, source_cursor) = match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("plan") => (
                update
                    .get("entries")
                    .and_then(|v| read_steps_with_completeness(v, true))?,
                extract_todo_source_cursor(update),
            ),
            Some("tool_call" | "tool_call_update") => self.steps_of_succeeded_call(update)?,
            _ => return None,
        };
        let emit_legacy = batch.explicit_empty
            || !batch.todos.is_empty()
            || (batch.skipped_count > 0
                && batch.malformed_count == 0
                && batch.truncated_count == 0);
        if batch.complete_input && (batch.explicit_empty || !batch.todos.is_empty()) {
            let content_key = batch_content_key(&batch);
            if self.last_emitted_content.as_ref() == Some(&content_key) {
                return None;
            }
            self.last_emitted_content = Some(content_key);
        } else if emit_legacy {
            self.last_emitted_content = None;
        }
        if emit_legacy {
            let _ = self.tx.send(NormalizedProgressEvent::TodoList {
                provider_item_id: None,
                status: NormalizedItemStatus::InProgress,
                todos: batch.todos.clone(),
            });
        }
        Some(NormalizedTodoPlanChange::from_snapshot_batch(
            None,
            NormalizedItemStatus::InProgress,
            batch,
            true,
            source_cursor,
        ))
    }

    fn steps_of_succeeded_call(
        &mut self,
        update: &Value,
    ) -> Option<(ParsedTodoBatch, Option<String>)> {
        let call = update.get("toolCallId").and_then(value_to_id)?;
        let opened_as_todo_write =
            self.todo_write_fallback_enabled && is_named_tool(update, TODO_WRITE_TOOL);
        let opened_as_steps = is_named_tool(update, STEPS_TOOL);
        if !self.open_calls.contains_key(&call)
            && (!(opened_as_steps || opened_as_todo_write)
                || self.open_calls.len() >= MAX_OPEN_CALLS)
        {
            return None;
        }
        let open = self.open_calls.entry(call.clone()).or_insert(OpenStepCall {
            batch: None,
            source_cursor: None,
            is_todo_write: opened_as_todo_write,
            merge_patch: false,
        });
        if opened_as_todo_write {
            open.is_todo_write = true;
        }
        if let Some(read) = update
            .pointer("/rawInput/steps")
            .and_then(|v| read_steps_with_completeness(v, true))
        {
            open.batch = Some(read);
        } else if self.todo_write_fallback_enabled && open.is_todo_write {
            if update.pointer("/rawInput/merge").and_then(Value::as_bool) == Some(true) {
                open.merge_patch = true;
                open.batch = None;
            } else if !open.merge_patch
                && let Some(read) = update
                    .pointer("/rawInput/todos")
                    .and_then(|v| read_steps_with_completeness(v, true))
            {
                open.batch = Some(read);
            }
        }
        if let Some(cursor) = extract_todo_source_cursor(update) {
            open.source_cursor = Some(cursor);
        }
        let status = update.get("status").and_then(Value::as_str);
        if status.is_none_or(is_still_open) {
            return None;
        }
        let ended = self.open_calls.remove(&call)?;
        if parse_item_status_for_event("", status) == NormalizedItemStatus::Completed {
            ended.batch.map(|batch| (batch, ended.source_cursor))
        } else {
            None
        }
    }
}

fn is_replay_update(update: &Value) -> bool {
    update.pointer("/_meta/isReplay").and_then(Value::as_bool) == Some(true)
}

fn is_still_open(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "pending" | "starting" | "in_progress" | "inprogress" | "running"
    )
}

fn is_named_tool(update: &Value, expected: &str) -> bool {
    let text = |key: &str| update.get(key).and_then(Value::as_str).map(str::trim);
    match text("name") {
        Some(name) => name == expected,
        None => text("title")
            .is_some_and(|title| title.strip_prefix("Run ").unwrap_or(title) == expected),
    }
}

fn batch_content_key(batch: &ParsedTodoBatch) -> Vec<(String, NormalizedTodoStatus)> {
    batch
        .todos
        .iter()
        .map(|entry| (entry.text.clone(), entry.status))
        .collect()
}

pub(super) fn is_steps_tool(update: &Value) -> bool {
    is_named_tool(update, STEPS_TOOL)
        || (!crate::mcp_schema_compat::is_class_b_off()
            && is_named_tool(update, TODO_WRITE_TOOL)
            && update.pointer("/rawInput/merge").and_then(Value::as_bool) != Some(true))
}

fn read_steps_with_completeness(steps: &Value, filter_skipped: bool) -> Option<ParsedTodoBatch> {
    let arr = steps.as_array()?;
    Some(parse_todo_entries_with_completeness(arr, filter_skipped))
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
            .filter_map(|event| match event {
                NormalizedProgressEvent::TodoList {
                    provider_item_id,
                    status,
                    todos,
                } => {
                    assert_eq!(provider_item_id, None);
                    assert_eq!(status, NormalizedItemStatus::InProgress);
                    Some(Value::Array(
                        todos.iter().map(|todo| todo.to_wire_json()).collect(),
                    ))
                }
                NormalizedProgressEvent::TodoPlanChange(_) => None,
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

    #[test]
    fn plan_change_tracks_completeness_clear_malformed_skipped_truncated_and_replay() {
        use super::super::live_progress::{
            NormalizedTodoChangeSemantics, TodoEnvelopeContext, TodoEnvelopeError,
        };
        use af_protocol::session_todos::{TodoPlanChangeSemantics, TodoPlanSource};

        let ctx = TodoEnvelopeContext {
            session_id: "sess-acp",
            root_thread_id: "thr-acp",
            turn_id: "turn-acp",
            attempt_id: "att-acp",
            generation: 1,
            plan_id: "plan-acp",
            source: TodoPlanSource::NativeTool,
            operation_id: "op-acp",
            base_revision: 0,
            correlation_id: "corr-acp",
        };
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpTodoReader::new(tx);

        let clear = reader
            .observe_with_plan_change(&json!({
                "sessionUpdate": "plan",
                "seq": 5,
                "entries": [],
            }))
            .expect("explicit empty plan change");
        assert!(clear.explicit_empty);
        assert!(clear.complete_input);
        assert_eq!(
            clear.semantics,
            NormalizedTodoChangeSemantics::ExplicitClear
        );
        assert_eq!(clear.source_cursor.as_deref(), Some("5"));
        let clear_env = clear.to_envelope(&ctx).expect("clear envelope");
        assert_eq!(clear_env.semantics, TodoPlanChangeSemantics::Clear);

        let replay = reader.observe_with_plan_change(&json!({
            "sessionUpdate": "plan",
            "_meta": { "isReplay": true },
            "entries": [{ "content": "Old", "status": "pending" }],
        }));
        assert!(replay.is_none());

        let malformed = reader
            .observe_with_plan_change(&json!({
                "sessionUpdate": "plan",
                "entries": [1, { "status": "pending" }],
            }))
            .expect("malformed plan change");
        assert!(!malformed.explicit_empty);
        assert!(!malformed.complete_input);
        assert_eq!(malformed.malformed_count, 2);
        assert_eq!(
            malformed.semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );
        assert_eq!(
            malformed.to_envelope(&ctx),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );

        let oversized: Vec<Value> = (0..258)
            .map(|i| json!({ "content": format!("Step {i}"), "status": "pending" }))
            .collect();
        let truncated = reader
            .observe_with_plan_change(&json!({
                "sessionUpdate": "plan",
                "entries": oversized,
            }))
            .expect("truncated plan change");
        assert_eq!(truncated.entries.len(), 256);
        assert_eq!(truncated.truncated_count, 2);
        assert!(!truncated.complete_input);
        assert_eq!(
            truncated.to_envelope(&ctx),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );

        assert!(
            reader
                .observe_with_plan_change(&steps_call(
                    "skip-1",
                    json!([
                        { "title": "Inspect", "status": "done" },
                        { "title": "Optional", "status": "skipped" },
                    ]),
                ))
                .is_none()
        );
        let skipped = reader
            .observe_with_plan_change(&ended("skip-1", "completed"))
            .expect("skipped steps change");
        assert!(!skipped.complete_input);
        assert_eq!(skipped.skipped_count, 1);
        assert_eq!(
            skipped.semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );
        assert_eq!(
            skipped.to_envelope(&ctx),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );

        assert!(
            reader
                .observe_with_plan_change(&steps_call(
                    "fail-1",
                    json!([{ "title": "Dropped", "status": "done" }]),
                ))
                .is_none()
        );
        assert!(
            reader
                .observe_with_plan_change(&ended("fail-1", "failed"))
                .is_none()
        );

        assert!(
            reader
                .observe_with_plan_change(&steps_call(
                    "ok-1",
                    json!([
                        { "id": "a", "title": "Inspect code", "status": "completed" },
                        { "id": "b", "title": "Fix parser", "status": "in_progress" },
                    ]),
                ))
                .is_none()
        );
        let ok = reader
            .observe_with_plan_change(&ended("ok-1", "completed"))
            .expect("complete steps change");
        assert_eq!(ok.semantics, NormalizedTodoChangeSemantics::ReplaceComplete);
        assert!(ok.complete_input);
        let ok_env = ok.to_envelope(&ctx).expect("replace envelope");
        assert_eq!(ok_env.semantics, TodoPlanChangeSemantics::ReplaceComplete);
        assert_eq!(ok_env.entries.len(), 2);

        let mut received = 0usize;
        while rx.try_recv().is_ok() {
            received += 1;
        }
        assert_eq!(received, 4);
    }

    #[test]
    fn acp_plan_filters_skipped_entries_and_marks_snapshot_incomplete() {
        use super::super::live_progress::{
            NormalizedTodoChangeSemantics, TodoEnvelopeContext, TodoEnvelopeError,
        };
        use af_protocol::session_todos::TodoPlanSource;

        let ctx = TodoEnvelopeContext {
            session_id: "sess-acp-skip",
            root_thread_id: "thr-acp-skip",
            turn_id: "turn-acp-skip",
            attempt_id: "att-acp-skip",
            generation: 1,
            plan_id: "plan-acp-skip",
            source: TodoPlanSource::NativeTool,
            operation_id: "op-acp-skip",
            base_revision: 0,
            correlation_id: "corr-acp-skip",
        };
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpTodoReader::new(tx);

        let mixed = reader
            .observe_with_plan_change(&json!({
                "sessionUpdate": "plan",
                "entries": [
                    { "content": "Inspect", "status": "completed" },
                    { "content": "Optional", "status": "skipped" },
                ],
            }))
            .expect("mixed plan change");
        assert!(!mixed.complete_input);
        assert!(!mixed.explicit_empty);
        assert_eq!(mixed.skipped_count, 1);
        assert_eq!(mixed.entries.len(), 1);
        assert_eq!(mixed.entries[0].text, "Inspect");
        assert_eq!(
            mixed.semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );
        assert_eq!(
            mixed.to_envelope(&ctx),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );
        match rx.try_recv().expect("legacy mixed todo list") {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 1);
                assert_eq!(todos[0].text, "Inspect");
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }

        let only_skipped = reader
            .observe_with_plan_change(&json!({
                "sessionUpdate": "plan",
                "entries": [{ "content": "Optional", "status": " SKIPPED " }],
            }))
            .expect("only-skipped plan change");
        assert!(!only_skipped.complete_input);
        assert!(!only_skipped.explicit_empty);
        assert_eq!(only_skipped.skipped_count, 1);
        assert!(only_skipped.entries.is_empty());
        assert_eq!(
            only_skipped.semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );
        assert_eq!(
            only_skipped.to_envelope(&ctx),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );
        match rx.try_recv().expect("legacy empty filtered todo list") {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert!(todos.is_empty());
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }

        reader.observe(&json!({
            "sessionUpdate": "plan",
            "entries": [{ "content": "Live only", "status": "pending" }],
        }));
        match rx.try_recv().expect("legacy observe todo list") {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 1);
                assert_eq!(todos[0].text, "Live only");
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }
        match rx.try_recv().expect("normalized observe plan change") {
            NormalizedProgressEvent::TodoPlanChange(change) => {
                assert_eq!(
                    change.semantics,
                    NormalizedTodoChangeSemantics::ReplaceComplete
                );
                assert!(change.complete_input);
                assert_eq!(change.entries.len(), 1);
                assert_eq!(change.entries[0].text, "Live only");
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo plan change")
            }
        }
    }

    #[test]
    fn todo_write_updates_three_to_one_completed_clears_and_ignores_merge_or_failure() {
        let lists_with_fallback = |updates: &[Value]| -> Vec<Value> {
            let (tx, mut rx) = unbounded_channel();
            let mut reader = AcpTodoReader::with_todo_write_fallback(tx, true);
            for update in updates {
                reader.observe(update);
            }
            drop(reader);
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|event| match event {
                    NormalizedProgressEvent::TodoList { todos, .. } => Some(Value::Array(
                        todos.iter().map(|todo| todo.to_wire_json()).collect(),
                    )),
                    _ => None,
                })
                .collect()
        };
        let todo_write_open = |id: &str, merge: bool, todos: Value| {
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": "todo_write",
                "rawInput": { "merge": merge, "todos": todos },
            })
        };
        let todo_write_done = |id: &str, status: &str, merge: bool, todos: Value| {
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "title": "Updating plan",
                "status": status,
                "rawInput": { "merge": merge, "todos": todos },
            })
        };
        let three_pending = json!([
            { "id": "1", "content": "Task 1", "status": "pending" },
            { "id": "2", "content": "Task 2", "status": "pending" },
            { "id": "3", "content": "Task 3", "status": "pending" },
        ]);
        let first_done = json!([
            { "id": "1", "content": "Task 1", "status": "completed" },
            { "id": "2", "content": "Task 2", "status": "pending" },
            { "id": "3", "content": "Task 3", "status": "pending" },
        ]);
        let partial = json!([{ "id": "2", "content": "Task 2", "status": "in_progress" }]);
        let mut updates = vec![
            todo_write_open("tw-1", false, three_pending.clone()),
            todo_write_done("tw-1", "completed", false, three_pending),
            todo_write_open("tw-2", false, first_done.clone()),
            todo_write_done("tw-2", "completed", false, first_done),
            todo_write_open("tw-3", true, partial.clone()),
            todo_write_done("tw-3", "completed", true, partial.clone()),
            todo_write_open("tw-latch", true, partial.clone()),
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tw-latch",
                "title": "Updating plan",
                "status": "completed",
                "rawInput": { "todos": partial },
            }),
        ];
        for refused in ["failed", "rejected", "cancelled", "declined"] {
            let id = format!("tw-{refused}");
            let bad = json!([{ "id": "9", "content": refused, "status": "pending" }]);
            updates.push(todo_write_open(&id, false, bad.clone()));
            updates.push(todo_write_done(&id, refused, false, bad));
        }
        updates.push(todo_write_open("tw-5", false, json!([])));
        updates.push(todo_write_done("tw-5", "completed", false, json!([])));

        assert_eq!(
            lists_with_fallback(&updates),
            [
                json!([
                    { "id": "1", "text": "Task 1", "status": "pending" },
                    { "id": "2", "text": "Task 2", "status": "pending" },
                    { "id": "3", "text": "Task 3", "status": "pending" },
                ]),
                json!([
                    { "id": "1", "text": "Task 1", "status": "completed" },
                    { "id": "2", "text": "Task 2", "status": "pending" },
                    { "id": "3", "text": "Task 3", "status": "pending" },
                ]),
                json!([]),
            ]
        );
        assert!(!is_steps_tool(&todo_write_open("tw-merge", true, partial)));
    }

    #[test]
    fn identical_plan_after_todo_write_emits_only_once_keeping_ids() {
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpTodoReader::with_todo_write_fallback(tx, true);
        let first_done = json!([
            { "id": "1", "content": "할 일 1", "status": "completed" },
            { "id": "2", "content": "할 일 2", "status": "pending" },
            { "id": "3", "content": "할 일 3", "status": "pending" },
        ]);
        reader.observe(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tw-dup-1",
            "title": "todo_write",
            "rawInput": { "merge": false, "todos": first_done },
        }));
        reader.observe(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "tw-dup-1",
            "title": "Updating plan",
            "status": "completed",
            "rawInput": { "merge": false, "todos": first_done },
        }));
        reader.observe(&json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "할 일 1", "priority": "medium", "status": "completed" },
                { "content": "할 일 2", "priority": "medium", "status": "pending" },
                { "content": "할 일 3", "priority": "medium", "status": "pending" },
            ],
        }));
        reader.observe(&json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "할 일 1", "priority": "medium", "status": "completed" },
                { "content": "할 일 2", "priority": "medium", "status": "completed" },
                { "content": "할 일 3", "priority": "medium", "status": "pending" },
            ],
        }));
        reader.observe(&json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "할 일 1", "priority": "medium", "status": "completed" },
                { "content": "할 일 2", "priority": "medium", "status": "skipped" },
                { "content": "할 일 3", "priority": "medium", "status": "pending" },
            ],
        }));
        reader.observe(&json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "할 일 1", "priority": "medium", "status": "completed" },
                { "content": "할 일 2", "priority": "medium", "status": "completed" },
                { "content": "할 일 3", "priority": "medium", "status": "pending" },
            ],
        }));
        drop(reader);
        let events: Vec<NormalizedProgressEvent> =
            std::iter::from_fn(|| rx.try_recv().ok()).collect();
        let lists: Vec<Value> = events
            .iter()
            .filter_map(|e| match e {
                NormalizedProgressEvent::TodoList { todos, .. } => Some(Value::Array(
                    todos.iter().map(|t| t.to_wire_json()).collect(),
                )),
                _ => None,
            })
            .collect();
        let changes = events
            .iter()
            .filter(|e| matches!(e, NormalizedProgressEvent::TodoPlanChange(_)))
            .count();
        assert_eq!(changes, 4);
        assert_eq!(
            lists,
            [
                json!([
                    { "id": "1", "text": "할 일 1", "status": "completed" },
                    { "id": "2", "text": "할 일 2", "status": "pending" },
                    { "id": "3", "text": "할 일 3", "status": "pending" },
                ]),
                json!([
                    { "text": "할 일 1", "status": "completed" },
                    { "text": "할 일 2", "status": "completed" },
                    { "text": "할 일 3", "status": "pending" },
                ]),
                json!([
                    { "text": "할 일 1", "status": "completed" },
                    { "text": "할 일 3", "status": "pending" },
                ]),
                json!([
                    { "text": "할 일 1", "status": "completed" },
                    { "text": "할 일 2", "status": "completed" },
                    { "text": "할 일 3", "status": "pending" },
                ]),
            ]
        );
    }

    #[test]
    fn disabling_todo_write_fallback_keeps_standard_plan_and_drops_todo_write() {
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpTodoReader::with_todo_write_fallback(tx, false);
        reader.observe(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tw-off",
            "title": "todo_write",
            "rawInput": { "merge": false, "todos": [{ "id": "1", "content": "Ignored", "status": "pending" }] },
        }));
        reader.observe(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "tw-off",
            "title": "Updating plan",
            "status": "completed",
            "rawInput": { "merge": false, "todos": [{ "id": "1", "content": "Ignored", "status": "pending" }] },
        }));
        reader.observe(&json!({
            "sessionUpdate": "plan",
            "entries": [{ "content": "Standard plan item", "priority": "medium", "status": "completed" }],
        }));
        drop(reader);
        let got: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|event| match event {
                NormalizedProgressEvent::TodoList { todos, .. } => Some(Value::Array(
                    todos.iter().map(|t| t.to_wire_json()).collect(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            got,
            [json!([{ "text": "Standard plan item", "status": "completed" }])]
        );
    }
}
