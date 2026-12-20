mod codex_output;

use std::fmt::Write;

use af_redact::redact_sensitive_text_untruncated;
use serde::Serialize;
use serde_json::{Value, json};

const MAX_FILES: usize = 64;
const MAX_PATCH: usize = 4096;
const MAX_TURN_PATCH: usize = 16384;
const MAX_PATH: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Read,
    Edit,
    Add,
    Delete,
    Rename,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Requested,
    Proposed,
    Reported,
    Applied,
    Read,
    Failed,
}

impl Action {
    fn state(self, status: Option<&str>, pending: bool) -> State {
        match status {
            Some("completed" | "success" | "succeeded" | "applied") => {
                if self == Self::Read {
                    State::Read
                } else {
                    State::Applied
                }
            }
            Some("failed" | "declined" | "cancelled" | "rejected") => State::Failed,
            Some("in_progress" | "inProgress" | "pending" | "proposed") => self.pending(),
            _ if pending => self.pending(),
            _ => State::Reported,
        }
    }

    fn pending(self) -> State {
        if self == Self::Read {
            State::Requested
        } else {
            State::Proposed
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct File {
    #[serde(skip)]
    call: Option<String>,
    path: String,
    action: Action,
    state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<String>,
    patch_truncated: bool,
}

#[derive(Default, Serialize)]
pub(crate) struct FileEvidence {
    files: Vec<File>,
    truncated: bool,
    #[serde(skip)]
    patch_bytes: usize,
    #[serde(skip)]
    pending_acp: std::collections::BTreeMap<String, (Action, State)>,
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

fn path_of(v: &Value) -> Option<&str> {
    ["file_path", "filePath", "notebook_path", "path"]
        .into_iter()
        .find_map(|k| field(v, k))
}

fn call_id(id: Option<&str>) -> Option<&str> {
    id.filter(|s| !s.is_empty() && s.len() <= 256)
}

fn prefix(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn supplied_patch(v: &Value) -> Option<&str> {
    field(v, "patch").or_else(|| field(v, "diff"))
}

impl FileEvidence {
    pub(crate) fn has_records(&self) -> bool {
        !self.files.is_empty() || self.truncated
    }

    pub(crate) fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    pub(crate) fn finish(mut self, stream_truncated: bool) -> Option<Value> {
        self.truncated |= stream_truncated;
        if !self.has_records() {
            return None;
        }
        Some(json!(self))
    }

    fn stored_path(&mut self, path: &str) -> Option<String> {
        if path.trim().is_empty() {
            return None;
        }
        if path.len() <= MAX_PATH && !path.chars().any(char::is_control) {
            let clean = redact_sensitive_text_untruncated(path);
            if clean == path {
                return Some(clean);
            }
        }
        self.truncated = true;
        None
    }

    fn set_state(&mut self, index: usize, action: Action, state: State) -> Option<usize> {
        let file = &self.files[index];
        if file.state != state && (file.patch.is_some() || file.patch_truncated) {
            if self.files.len() == MAX_FILES {
                self.truncated = true;
                return None;
            }
            let file = &mut self.files[index];
            let next = File {
                call: file.call.take(),
                path: file.path.clone(),
                action,
                state,
                patch: None,
                patch_truncated: false,
            };
            self.files.push(next);
            return Some(self.files.len() - 1);
        }
        self.files[index].action = action;
        self.files[index].state = state;
        Some(index)
    }

    fn observe(
        &mut self,
        call: Option<&str>,
        path: &str,
        action: Action,
        state: State,
    ) -> Option<usize> {
        let call = call_id(call);
        if let Some(index) = call.and_then(|id| {
            self.files
                .iter()
                .position(|f| f.call.as_deref() == Some(id) && f.path == path)
        }) {
            return self.set_state(index, action, state);
        }
        if self.files.len() == MAX_FILES {
            self.truncated = true;
            return None;
        }
        let clean_path = self.stored_path(path)?;
        self.files.push(File {
            call: call.map(str::to_owned),
            path: clean_path,
            action,
            state,
            patch: None,
            patch_truncated: false,
        });
        Some(self.files.len() - 1)
    }

    fn patch(&mut self, index: usize, patch: &str, partial: bool) {
        let file = &mut self.files[index];
        self.patch_bytes -= file.patch.as_ref().map_or(0, String::len);
        let budget = MAX_PATCH.min(MAX_TURN_PATCH - self.patch_bytes);
        let preview = prefix(patch, budget);
        let mut clean = redact_sensitive_text_untruncated(preview);
        let end = prefix(&clean, budget).len();
        file.patch_truncated = partial || preview.len() < patch.len() || end < clean.len();
        clean.truncate(end);
        self.patch_bytes += clean.len();
        file.patch = (!clean.is_empty() || !file.patch_truncated).then_some(clean);
    }

    fn changes(&mut self, item: &Value, pending: bool) {
        let Some(changes) = item["changes"].as_array() else {
            return;
        };
        self.truncated |= changes.len() > MAX_FILES;
        for change in changes.iter().take(MAX_FILES) {
            let Some(path) = field(change, "path") else {
                continue;
            };
            let kind = field(change, "change")
                .or_else(|| field(change, "kind"))
                .or_else(|| field(&change["kind"], "type"));
            let moved = field(&change["kind"], "move_path");
            let (path, action) = match (kind, moved) {
                (_, Some(dst)) => (dst, Action::Rename),
                (Some("add" | "create"), _) => (path, Action::Add),
                (Some("delete" | "remove"), _) => (path, Action::Delete),
                (Some("rename" | "move"), _) => (path, Action::Rename),
                _ => (path, Action::Edit),
            };
            let status = field(change, "status").or_else(|| field(item, "status"));
            let state = action.state(status, pending);
            if let Some(index) = self.observe(field(item, "id"), path, action, state)
                && let Some(patch) = supplied_patch(change)
            {
                self.patch(index, patch, false);
            }
        }
    }

    pub(crate) fn codex(&mut self, event: &Value) {
        let pending = match field(event, "type") {
            Some("item.started") => true,
            Some("item.completed" | "item.updated") => false,
            _ => return,
        };
        let item = &event["item"];
        match field(item, "type") {
            Some("file_change") => self.changes(item, pending),
            Some("command_execution") => {
                let output = match (field(event, "type"), item["exit_code"].as_i64()) {
                    (Some("item.completed"), Some(0))
                        if item
                            .get("status")
                            .is_none_or(|status| status == "completed") =>
                    {
                        field(item, "command").and_then(codex_output::output_path)
                    }
                    _ => None,
                };
                if let Some(path) = &output {
                    self.observe(field(item, "id"), path, Action::Edit, State::Reported);
                }
                let Some(actions) = item["command_actions"]
                    .as_array()
                    .or_else(|| item["commandActions"].as_array())
                else {
                    return;
                };
                let status = if item["exit_code"].as_i64().is_some_and(|v| v != 0) {
                    Some("failed")
                } else {
                    field(item, "status")
                };
                for action in actions.iter().filter(|a| field(a, "type") == Some("read")) {
                    if let Some(path) = field(action, "path")
                        && output.as_deref() != Some(path.trim_start_matches("./"))
                    {
                        self.observe(
                            field(item, "id"),
                            path,
                            Action::Read,
                            Action::Read.state(status, pending),
                        );
                    }
                }
            }
            Some("tool_call" | "tool_use" | "function_call") => self.tool_call(item),
            _ => {}
        }
    }

    fn tool_call(&mut self, tool: &Value) {
        if field(tool, "toolKind") == Some("file_edit") {
            self.changes(tool, true);
            return;
        }
        let name = field(tool, "name")
            .or_else(|| field(tool, "tool"))
            .or_else(|| field(tool, "toolName"))
            .or_else(|| field(&tool["function"], "name"));
        let action = match name {
            Some("Read" | "read_file") => Action::Read,
            Some(
                "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "edit_file" | "write_file"
                | "replace",
            ) => Action::Edit,
            _ if field(tool, "toolKind") == Some("file_read") => Action::Read,
            _ => return,
        };
        let path = path_of(tool)
            .or_else(|| {
                ["input", "arguments", "args"]
                    .into_iter()
                    .find_map(|k| path_of(&tool[k]))
            })
            .or_else(|| path_of(&tool["function"]["arguments"]));
        if let Some(path) = path {
            self.observe(
                field(tool, "id"),
                path,
                action,
                action.state(field(tool, "status"), true),
            );
        }
    }

    fn result_owner(&self, blocks: &[Value], result: &Value) -> Option<usize> {
        let results = blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| field(b, "type") == Some("tool_result"));
        let explicit = result
            .get("tool_use_id")
            .or_else(|| result.get("toolUseId"));
        let mut candidates = results.clone();
        let (first, _) = candidates.next()?;
        if explicit.is_none() && candidates.next().is_none() {
            return Some(first);
        }
        let mut matches = results.filter(|(_, block)| {
            let Some(id) = call_id(field(block, "tool_use_id")) else {
                return false;
            };
            if let Some(explicit) = explicit {
                return explicit.as_str() == Some(id);
            }
            path_of(result).is_some_and(|path| {
                self.files
                    .iter()
                    .any(|f| f.call.as_deref() == Some(id) && f.path == path)
            })
        });
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    fn tool_result(&mut self, block: &Value, result: Option<&Value>) {
        let Some(id) = call_id(field(block, "tool_use_id")) else {
            return;
        };
        let Some(index) = self
            .files
            .iter()
            .position(|f| f.call.as_deref() == Some(id))
        else {
            return;
        };
        let action = self.files[index].action;
        if block["is_error"].as_bool() == Some(true) {
            self.set_state(index, action, State::Failed);
            return;
        }
        let actual = result.and_then(path_of);
        let new_path = match actual.filter(|p| *p != self.files[index].path) {
            Some(path) => match self.stored_path(path) {
                Some(clean) => Some(clean),
                None => return,
            },
            None => None,
        };
        let Some(index) = self.set_state(index, action, action.state(Some("completed"), false))
        else {
            return;
        };
        if let Some(path) = new_path {
            self.files[index].path = path;
        }
        if action == Action::Read {
            return;
        }
        let Some(result) = result else {
            return;
        };
        if field(result, "type") == Some("create") {
            self.files[index].action = Action::Add;
        }
        if let Some(raw) = supplied_patch(result) {
            self.patch(index, raw, false);
        } else if let Some((text, partial)) = structured_patch(&result["structuredPatch"]) {
            self.patch(index, &text, partial);
        }
    }

    pub(crate) fn cli_message(&mut self, event: &Value) {
        if event["isReplay"] == true || event["is_replay"] == true {
            return;
        }
        match field(event, "type") {
            Some("assistant" | "user") => {
                let Some(blocks) = event.pointer("/message/content").and_then(Value::as_array)
                else {
                    return;
                };
                let is_assistant = field(event, "type") == Some("assistant");
                let result = event.get("tool_use_result").filter(|_| !is_assistant);
                let owner = result.and_then(|r| self.result_owner(blocks, r));
                for (index, block) in blocks.iter().enumerate() {
                    match (is_assistant, field(block, "type")) {
                        (true, Some("tool_use" | "tool_call" | "function_call")) => {
                            self.tool_call(block)
                        }
                        (false, Some("tool_result")) => {
                            self.tool_result(block, result.filter(|_| owner == Some(index)));
                        }
                        _ => {}
                    }
                }
            }
            Some("tool_use" | "tool_call" | "function_call") => self.tool_call(event),
            _ => {
                for key in [
                    "toolCalls",
                    "tool_calls",
                    "toolUses",
                    "tool_uses",
                    "tools",
                    "toolEvents",
                    "tool_events",
                ] {
                    if let Some(tools) = event[key].as_array() {
                        for tool in tools {
                            self.tool_call(tool);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn acp(&mut self, update: &Value) {
        let Some(id) = call_id(field(update, "toolCallId")) else {
            return;
        };
        let status = field(update, "status");
        let mut prior = self.pending_acp.get(id).copied();
        for index in 0..self.files.len() {
            let file = &self.files[index];
            if file.call.as_deref() != Some(id) {
                continue;
            }
            let action = file.action;
            let state = status.map_or(file.state, |s| action.state(Some(s), true));
            self.set_state(index, action, state);
            prior = Some((action, state));
        }
        let action = match field(update, "kind") {
            Some("read") => Some(Action::Read),
            Some("edit") => Some(Action::Edit),
            Some("delete") => Some(Action::Delete),
            Some("move") => Some(Action::Rename),
            None => prior.map(|(action, _)| action),
            _ => None,
        };
        let state_for = |action: Action| {
            if status.is_none()
                && let Some((kind, state)) = prior
                && kind == action
            {
                return state;
            }
            action.state(status, true)
        };
        let mut has_path = false;
        if let Some(content) = update["content"].as_array() {
            for diff in content.iter().filter(|d| field(d, "type") == Some("diff")) {
                let Some(path) = field(diff, "path") else {
                    continue;
                };
                let action = action.unwrap_or(Action::Edit);
                has_path = true;
                if let Some(index) = self.observe(Some(id), path, action, state_for(action))
                    && let Some(raw) = supplied_patch(diff)
                {
                    self.patch(index, raw, false);
                }
            }
        }
        let Some(action) = action else {
            return;
        };
        if let Some(locations) = update["locations"].as_array() {
            for loc in locations {
                if let Some(path) = field(loc, "path") {
                    has_path = true;
                    self.observe(Some(id), path, action, state_for(action));
                }
            }
        }
        if !has_path && let Some(path) = path_of(&update["rawInput"]) {
            has_path = true;
            self.observe(Some(id), path, action, state_for(action));
        }
        if has_path {
            self.pending_acp.remove(id);
        } else if let Some(pending) = self.pending_acp.get_mut(id) {
            *pending = (action, state_for(action));
        } else if prior.is_none() && self.pending_acp.len() < MAX_FILES {
            self.pending_acp
                .insert(id.to_owned(), (action, state_for(action)));
        }
    }
}

fn structured_patch(hunks: &Value) -> Option<(String, bool)> {
    let hunks = hunks.as_array().filter(|h| !h.is_empty())?;
    let mut text = String::new();
    for hunk in hunks {
        let lines = hunk["lines"].as_array()?;
        let header = format!(
            "@@ -{},{} +{},{} @@",
            hunk["oldStart"].as_u64()?,
            hunk["oldLines"].as_u64()?,
            hunk["newStart"].as_u64()?,
            hunk["newLines"].as_u64()?
        );
        for line in std::iter::once(Some(header.as_str())).chain(lines.iter().map(Value::as_str)) {
            let line = line?;
            if text.len() == MAX_PATCH {
                return Some((text, true));
            }
            let kept = prefix(line, MAX_PATCH - text.len() - 1);
            writeln!(&mut text, "{kept}").ok()?;
            if kept.len() < line.len() {
                return Some((text, true));
            }
        }
    }
    Some((text, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_runner::capture_test_cli_stream;

    #[test]
    fn codex_shell_output_requires_a_successful_completed_event() {
        for (kind, status, exit, expected) in [
            ("item.completed", Some("failed"), Some(0), false),
            ("item.completed", Some("completed"), Some(1), false),
            ("item.completed", Some("completed"), None, false),
            ("item.completed", None, Some(0), true),
            ("item.completed", Some("completed"), Some(0), true),
            ("item.started", None, Some(0), false),
            ("item.updated", None, Some(0), false),
        ] {
            let mut item = json!({"type":"command_execution","command":"echo hello > output.txt"});
            if let Some(status) = status {
                item["status"] = json!(status);
            }
            if let Some(exit) = exit {
                item["exit_code"] = json!(exit);
            }
            let mut evidence = FileEvidence::default();
            evidence.codex(&json!({"type":kind, "item":item}));
            assert_eq!(
                evidence.has_records(),
                expected,
                "{kind} {status:?} {exit:?}"
            );
        }
    }

    #[test]
    fn codex_shell_output_keeps_edits_when_read_actions_are_present() {
        for read_path in ["out", "./out", "././out"] {
            let mut evidence = FileEvidence::default();
            evidence.codex(&json!({
                "type":"item.completed",
                "item":{
                    "id":"cmd","type":"command_execution","command":"echo hi > ././out","exit_code":0,
                    "command_actions":[{"type":"read","path":read_path},{"type":"read","path":"in"}]
                }
            }));
            let result = evidence.finish(false).unwrap();
            let files = result["files"].as_array().unwrap();
            assert_eq!(files.len(), 2);
            assert_eq!(files[0]["action"], "edit");
            assert_eq!(files[0]["path"], "out");
            assert_eq!(files[1]["action"], "read");
            assert_eq!(files[1]["path"], "in");
        }
    }

    #[test]
    fn turn_diff_caps_file_count_and_patch_bytes_before_persistence() {
        let large = "한".repeat(MAX_PATCH);
        let changes = (0..MAX_FILES * 3).map(|n| {
            json!({"path": format!("src/file{n}"), "kind":"update", "diff": if n < 7 { large.as_str() } else { "" }})
        }).collect::<Vec<_>>();
        let line = json!({"type":"item.completed","item":{"type":"file_change","id":"i1","status":"completed","changes":changes}});
        let (out, files) = capture_test_cli_stream(
            "codex",
            &format!("{line}\n{{\"last_agent_message\":\"ok\"}}"),
        );
        assert_eq!(out.text, "ok");
        let evidence = files.unwrap();
        assert_eq!(evidence["truncated"], true);
        let files = evidence["files"].as_array().unwrap();
        assert_eq!(files.len(), MAX_FILES);
        assert_eq!(
            files.last().unwrap()["path"],
            format!("src/file{}", MAX_FILES - 1)
        );
        assert!(
            files
                .iter()
                .all(|f| f["patch"].as_str().is_none_or(|p| p.len() <= MAX_PATCH))
        );
        assert!(
            files
                .iter()
                .filter_map(|f| f["patch"].as_str())
                .map(str::len)
                .sum::<usize>()
                <= MAX_TURN_PATCH
        );
        assert_eq!(files[0]["patch"].as_str().unwrap().len(), 4095);
        assert_eq!(files[0]["patchTruncated"], true);
        assert!(files[6].get("patch").is_none());
        assert_eq!(files[6]["patchTruncated"], true);
        assert_eq!(files[7]["patch"], "");
        assert_eq!(files[7]["patchTruncated"], false);
    }

    #[test]
    fn turn_diff_does_not_promote_a_proposal_patch_to_an_applied_patch() {
        let start = json!({"type":"item.started","item":{"type":"file_change","id":"f",
            "changes":[{"path":"app.rs","kind":"update","diff":"+proposal"}]}});
        let end = json!({"type":"item.completed","item":{"type":"file_change","id":"f","status":"completed",
            "changes":[{"path":"app.rs","kind":"update"}]}});
        let (output, files) = capture_test_cli_stream("codex", &format!("{start}\n{end}"));
        assert!(output.text.is_empty());
        let evidence = files.unwrap();
        assert_eq!(evidence["files"][0]["state"], "proposed");
        assert_eq!(evidence["files"][0]["patch"], "+proposal");
        assert_eq!(evidence["files"][1]["state"], "applied");
        assert!(evidence["files"][1].get("patch").is_none());
    }

    #[test]
    fn turn_diff_claude_matches_tool_results_by_id_not_order() {
        let calls = json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":"r","name":"Read","input":{"file_path":"a.rs"}},
            {"type":"tool_use","id":"w","name":"Edit","input":{"file_path":"b.rs"}},
            {"type":"tool_use","id":"p","name":"Write","input":{"file_path":"c.rs","content":"not a patch"}},
            {"type":"tool_use","id":"x","name":"Edit","input":{"file_path":"d.rs"}}
        ]}});
        let edit = json!({"type":"user","tool_use_result":{"filePath":"/repo/b.rs","structuredPatch":[
            {"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-x","+y"]}
        ]},"message":{"content":[{"type":"tool_result","tool_use_id":"w"}]}});
        let results = json!({"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"x","is_error":true},
            {"type":"tool_result","tool_use_id":"r"}
        ]}});
        let (_, files) = capture_test_cli_stream("claude", &format!("{calls}\n{edit}\n{results}"));
        let evidence = files.unwrap();
        let files = evidence["files"].as_array().unwrap();
        assert_eq!(files.len(), 4);
        assert_eq!(files[0]["state"], "read");
        assert_eq!(files[1]["path"], "/repo/b.rs");
        assert_eq!(files[1]["state"], "applied");
        assert_eq!(files[1]["patch"], "@@ -1,1 +1,1 @@\n-x\n+y\n");
        assert_eq!(files[2]["state"], "proposed");
        assert!(files[2].get("patch").is_none());
        assert_eq!(files[3]["state"], "failed");
    }

    #[test]
    fn turn_diff_assigns_shared_result_only_to_a_unique_owner() {
        for (other_path, explicit_id, expected) in [
            ("same", None, None),
            ("other", None, Some(0)),
            ("same", Some("b"), Some(1)),
            ("other", Some("unknown"), None),
        ] {
            let mut evidence = FileEvidence::default();
            for (id, path) in [("a", "same"), ("b", other_path)] {
                evidence.cli_message(&json!({"type":"tool_use","name":"Edit","id":id,"path":path}));
            }
            let mut result = json!({"path":"same","type":"create","patch":"+change"});
            if let Some(id) = explicit_id {
                result["tool_use_id"] = json!(id);
            }
            evidence.cli_message(&json!({"type":"user","tool_use_result":result,"message":{"content":[
                {"type":"tool_result","tool_use_id":"b"},{"type":"tool_result","tool_use_id":"a"}
            ]}}));
            let output = evidence.finish(false).unwrap();
            let files = output["files"].as_array().unwrap();
            assert_eq!(files.len(), 2);
            for (index, file) in files.iter().enumerate() {
                assert_eq!(file["state"], "applied");
                if Some(index) == expected {
                    assert_eq!(file["patch"], "+change");
                    assert_eq!(file["action"], "add");
                } else {
                    assert!(file.get("patch").is_none());
                    assert_eq!(file["action"], "edit");
                }
            }
        }
    }

    #[test]
    fn turn_diff_keeps_truncation_without_file_records() {
        let expected = Some(json!({"files":[],"truncated":true}));
        assert_eq!(FileEvidence::default().finish(true), expected);
        let mut evidence = FileEvidence::default();
        evidence.mark_truncated();
        assert_eq!(evidence.finish(false), expected);
        assert_eq!(FileEvidence::default().finish(false), None);
    }

    #[test]
    fn turn_diff_acp_updates_all_paths_only_for_matching_tool_call() {
        let mut collector = FileEvidence::default();
        collector.acp(&json!({"toolCallId":"one","kind":"edit","locations":[{"path":"first"},{"path":"second"}]}));
        collector.acp(&json!({"toolCallId":"two","kind":"read","rawInput":{"path":"notes"}}));
        collector.acp(&json!({"toolCallId":"one","status":"completed","content":[
            {"type":"diff","path":"first","patch":""},
            {"type":"diff","path":"second","oldText":"private original","newText":"private next"}
        ]}));
        let evidence = collector.finish(false).unwrap();
        let files = evidence["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[0]["state"], "applied");
        assert_eq!(files[0]["patch"], "");
        assert_eq!(files[1]["state"], "applied");
        assert!(files[1].get("patch").is_none());
        assert_eq!(files[2]["action"], "read");
        assert_eq!(files[2]["state"], "requested");
        assert!(!evidence.to_string().contains("private"));
    }

    #[test]
    fn turn_diff_does_not_treat_summaries_or_replayed_conversation_as_file_evidence() {
        let source = json!({"messages":[{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"earlier"}}]}}],
            "toolEvents":[{"name":"file_change","detail":"not an attributed path"}],"result":"I edited something"});
        let (output, files) = capture_test_cli_stream("claude", &source.to_string());
        assert_eq!(output.text, "I edited something");
        assert!(files.is_none());
    }
}
