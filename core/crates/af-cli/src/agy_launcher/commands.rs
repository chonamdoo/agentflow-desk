use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use af_host::agy_acp::{
    PermissionRequest, StreamCommandEvidence, ToolCallMapping, map_tool_call_update,
};
use serde_json::{Value, json};

use super::{AcpExitKind, extract_run_command_cwd};

#[derive(Default)]
pub(super) struct CommandStream {
    session_cwd: Option<PathBuf>,
    calls: BTreeMap<String, Call>,
    records: Vec<Option<StreamCommandEvidence>>,
    incomplete: bool,
    failed: bool,
    pub(super) dropped: usize,
}

#[derive(Default)]
struct Call {
    command: Option<String>,
    cwd: Option<PathBuf>,
    record: Option<usize>,
    state: CallState,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CallState {
    #[default]
    Pending,
    Approved,
    Started,
    ApprovedStarted,
    Rejected,
    RejectedStarted,
    Finished,
    Invalid,
    InvalidLocked,
    Redacted,
}

impl CallState {
    fn mark_invalid(&mut self) {
        *self = match *self {
            Self::Redacted => Self::Redacted,
            Self::Pending | Self::Started | Self::Invalid => Self::Invalid,
            Self::Approved
            | Self::ApprovedStarted
            | Self::Rejected
            | Self::RejectedStarted
            | Self::Finished
            | Self::InvalidLocked => Self::InvalidLocked,
        };
    }

    fn mark_invalid_locked(&mut self) {
        *self = match *self {
            Self::Redacted => Self::Redacted,
            _ => Self::InvalidLocked,
        };
    }

    fn reject(&mut self) {
        *self = match *self {
            Self::Pending => Self::Rejected,
            Self::Started => Self::RejectedStarted,
            Self::Rejected => Self::Rejected,
            Self::RejectedStarted => Self::RejectedStarted,
            Self::Approved
            | Self::ApprovedStarted
            | Self::Finished
            | Self::Invalid
            | Self::InvalidLocked => Self::InvalidLocked,
            Self::Redacted => Self::Redacted,
        };
    }

    fn can_bind_approval(self) -> bool {
        matches!(self, Self::Pending | Self::Started | Self::Invalid)
    }

    fn approve(&mut self) {
        *self = match *self {
            Self::Pending => Self::Approved,
            Self::Started => Self::ApprovedStarted,
            Self::Invalid => Self::InvalidLocked,
            other => other,
        };
    }

    fn on_update(&mut self, is_tool_call: bool, bad_name: bool) {
        if bad_name {
            self.mark_invalid();
        }
        match (*self, is_tool_call) {
            (Self::Redacted, _) => {}
            (Self::Finished, _) => self.mark_invalid_locked(),
            (Self::Pending, true) => *self = Self::Started,
            (Self::Approved, true) => *self = Self::ApprovedStarted,
            (Self::Rejected, true) => *self = Self::RejectedStarted,
            (Self::Started | Self::ApprovedStarted | Self::RejectedStarted, true) => {
                self.mark_invalid();
            }
            (Self::Invalid | Self::InvalidLocked, true) => {}
            (_, false) => {}
        }
    }

    fn finish(&mut self, ok: bool) {
        *self = match *self {
            Self::Redacted => Self::Redacted,
            Self::Pending | Self::Approved | Self::Started | Self::ApprovedStarted if ok => {
                Self::Finished
            }
            _ => Self::InvalidLocked,
        };
    }

    fn is_unverified(self) -> bool {
        !matches!(
            self,
            Self::Rejected | Self::RejectedStarted | Self::Finished
        )
    }
}

impl CommandStream {
    pub(super) fn new(session_cwd: &Path) -> Self {
        let canonical = std::fs::canonicalize(session_cwd)
            .unwrap_or_else(|_| af_boundary::judge::normalize(session_cwd));
        Self {
            session_cwd: Some(canonical),
            ..Self::default()
        }
    }

    fn within_session_cwd(&self, candidate: &Path) -> bool {
        self.session_cwd
            .as_deref()
            .is_some_and(|root| candidate.starts_with(root))
    }

    pub(super) fn rejected(&mut self, params: &Value, req: &PermissionRequest) {
        if req.tool_name != "run_command" {
            return;
        }
        let tool = params.get("toolCall").unwrap_or(&params["tool_call"]);
        let Some(id) = call_id(tool) else {
            return;
        };
        let call = self.calls.entry(id.to_owned()).or_default();
        call.state.reject();
    }

    pub(super) fn approved(&mut self, params: &Value, req: &PermissionRequest) {
        if req.tool_name != "run_command" {
            return;
        }
        let tool = params.get("toolCall").unwrap_or(&params["tool_call"]);
        let Some(id) = call_id(tool) else {
            self.incomplete = true;
            return;
        };
        let Some(args) = req.args.as_ref() else {
            self.incomplete = true;
            return;
        };
        let Some(command) = args
            .get("CommandLine")
            .or_else(|| args.get("command"))
            .and_then(Value::as_str)
        else {
            self.incomplete = true;
            return;
        };
        let resolved_cwd = extract_run_command_cwd(args, self.session_cwd.as_deref());
        let cwd_ok = match &resolved_cwd {
            Ok(Some(path)) => self.within_session_cwd(path),
            Ok(None) => true,
            Err(()) => false,
        };
        let call = self.calls.entry(id.to_owned()).or_default();
        if !call.state.can_bind_approval()
            || !cwd_ok
            || command.is_empty()
            || af_core::secret::secret_shaped(command).is_some()
            || call.command.as_deref().is_some_and(|old| old != command)
        {
            call.state.mark_invalid();
            return;
        }
        if let Ok(Some(path)) = resolved_cwd {
            if call.cwd.as_deref().is_some_and(|old| old != path) {
                call.state.mark_invalid();
                return;
            }
            call.cwd = Some(path);
        }
        call.state.approve();
        call.command = Some(command.to_owned());
    }

    pub(super) fn update(&mut self, params: &Value) {
        let update = params.get("update").unwrap_or(params);
        let kind = update
            .get("sessionUpdate")
            .or_else(|| update.get("type"))
            .and_then(Value::as_str);
        if !matches!(kind, Some("tool_call" | "tool_call_update")) {
            return;
        }
        let id = call_id(update);
        let name = update
            .get("name")
            .or_else(|| update.get("toolName"))
            .and_then(Value::as_str);
        let input = update.get("rawInput").or_else(|| update.get("args"));
        let known = id.is_some_and(|key| self.calls.contains_key(key));
        if !known
            && name != Some("run_command")
            && update["kind"] != "execute"
            && !input.is_some_and(|v| v.get("CommandLine").is_some() || v.get("command").is_some())
        {
            return;
        }
        let raw = &update["rawOutput"];
        let codes = [
            update.get("exitCode"),
            update.get("exit_code"),
            raw.get("exitCode"),
            raw.get("exit_code"),
        ];
        let mut has_zero = false;
        let mut failed = false;
        let mut malformed = false;
        for code in codes.into_iter().flatten() {
            match code.as_i64() {
                Some(0) => has_zero = true,
                Some(_) => failed = true,
                None => malformed = true,
            }
        }
        failed |= update["status"] == "failed"
            || raw["success"] == false
            || !raw["error"].is_null()
            || !update["error"].is_null()
            || raw["status"] == "failed"
            || update["success"] == false;
        self.failed |= failed;
        let Some(id) = id else {
            self.incomplete = true;
            match map_tool_call_update(params) {
                ToolCallMapping::Recorded(mut ev) => {
                    if ev.exit_code == Some(0) {
                        ev.exit_code = None;
                    }
                    self.records.push(Some(ev));
                }
                ToolCallMapping::DroppedSecret => self.dropped += 1,
                ToolCallMapping::NotCommand => {}
            }
            return;
        };
        let update_cwd = input
            .and_then(Value::as_object)
            .map(|obj| extract_run_command_cwd(obj, self.session_cwd.as_deref()));
        let update_cwd_invalid = match &update_cwd {
            Some(Err(())) => true,
            Some(Ok(Some(path))) => !self.within_session_cwd(path),
            _ => false,
        };
        let call = self.calls.entry(id.to_owned()).or_default();
        if failed || malformed || update_cwd_invalid {
            call.state.mark_invalid();
        }
        if let Some(Ok(Some(path))) = update_cwd {
            if call.cwd.as_deref().is_some_and(|old| old != path) {
                call.state.mark_invalid();
            } else {
                call.cwd = Some(path);
            }
        }
        if matches!(call.state, CallState::Rejected | CallState::RejectedStarted)
            && (update["status"] == "completed" || has_zero)
        {
            call.state.mark_invalid_locked();
        }
        if call.state == CallState::Redacted {
            return;
        }
        call.state.on_update(
            kind == Some("tool_call"),
            name.is_some_and(|n| n != "run_command"),
        );
        let mut merged = update.clone();
        if input.is_none()
            && let Some(command) = &call.command
        {
            merged["rawInput"] = json!({"CommandLine":command});
        }
        match map_tool_call_update(&merged) {
            ToolCallMapping::DroppedSecret => {
                if let Some(slot) = call.record {
                    self.records[slot] = None;
                }
                call.state = CallState::Redacted;
                self.dropped += 1;
                self.incomplete = true;
                return;
            }
            ToolCallMapping::NotCommand => {
                if update["status"] == "completed" {
                    call.state.mark_invalid();
                }
                return;
            }
            ToolCallMapping::Recorded(ev) => {
                if call.command.as_ref().is_some_and(|old| old != &ev.command) {
                    call.state.mark_invalid();
                    return;
                }
                call.command.get_or_insert_with(|| ev.command.clone());
                let slot = *call.record.get_or_insert_with(|| {
                    self.records.push(None);
                    self.records.len() - 1
                });
                self.records[slot] = Some(ev);
            }
        }
        if update["status"] == "completed" {
            let ok = has_zero
                && call.record.is_some_and(|slot| {
                    self.records[slot].as_ref().and_then(|ev| ev.exit_code) == Some(0)
                });
            call.state.finish(ok);
        }
    }

    pub(super) fn classify(&self, transport: AcpExitKind) -> AcpExitKind {
        if !matches!(transport, AcpExitKind::Completed | AcpExitKind::TurnEnd) {
            return transport;
        }
        if self.failed {
            return AcpExitKind::CommandFailed;
        }
        if self.incomplete || self.calls.values().any(|call| call.state.is_unverified()) {
            return AcpExitKind::CommandUnverified;
        }
        transport
    }

    pub(super) fn evidence(mut self) -> Vec<StreamCommandEvidence> {
        for call in self.calls.values() {
            if call.state != CallState::Finished
                && let Some(slot) = call.record
                && let Some(record) = &mut self.records[slot]
                && record.exit_code == Some(0)
            {
                record.exit_code = None;
            }
        }
        self.records.into_iter().flatten().collect()
    }
}

fn call_id(value: &Value) -> Option<&str> {
    value["toolCallId"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_failure_survives_missing_input_and_later_success() {
        let mut stream = CommandStream::default();
        stream.update(&json!({"sessionUpdate":"tool_call","toolCallId":"a","kind":"execute","status":"in_progress","rawOutput":{"exitCode":1}}));
        stream.update(&json!({"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawInput":{"CommandLine":"echo ok"},"rawOutput":{"exitCode":0}}));
        assert_eq!(
            stream.classify(AcpExitKind::Completed),
            AcpExitKind::CommandFailed
        );
        assert_eq!(stream.evidence()[0].exit_code, None);
    }

    #[test]
    fn explicit_failure_without_id_is_still_failure() {
        for signal in [
            json!({"status":"failed"}),
            json!({"exit_code":4}),
            json!({"rawOutput":{"success":false}}),
            json!({"error":"unsupported"}),
        ] {
            let mut stream = CommandStream::default();
            let mut update = json!({"sessionUpdate":"tool_call_update","name":"run_command"});
            update
                .as_object_mut()
                .unwrap()
                .extend(signal.as_object().unwrap().clone());
            stream.update(&update);
            assert_eq!(
                stream.classify(AcpExitKind::Completed),
                AcpExitKind::CommandFailed
            );
        }
    }
}
