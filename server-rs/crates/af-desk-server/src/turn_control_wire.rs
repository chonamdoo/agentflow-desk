use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

pub const CLAUDE_ASK_USER_QUESTION_TOOL: &str = "AskUserQuestion";

pub const CLAUDE_SUPERVISED_ASK_TOOLS: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "WebFetch",
    "WebSearch",
    "Read",
    "Glob",
    "Grep",
    "Task",
    "Agent",
    "mcp__*",
];

pub const CLAUDE_AUTO_EDIT_ASK_TOOLS: &[&str] = &["Bash(rm *)", "Bash(rmdir *)", "Bash(mv *)"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolApprovalVerdict {
    Allow,
    Deny { message: String },
    DeniedByUser { message: String },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCanUseToolRequest {
    pub request_id: String,
    pub tool_name: String,
    pub tool_input: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolApprovalOrigin {
    Standard,
    VerifiedDeskMcp,
}

pub struct LiveToolApprovalInput<'a> {
    pub request_id: &'a str,
    pub tool_name: &'a str,
    pub acp_kind: Option<&'a str>,
    pub tool_input: &'a Value,
    pub security_warning: Option<&'a str>,
    pub origin: ToolApprovalOrigin,
}

pub fn parse_claude_can_use_tool_request(val: &Value) -> Option<ClaudeCanUseToolRequest> {
    if val.get("type").and_then(Value::as_str) != Some("control_request") {
        return None;
    }
    let request_id = val
        .get("request_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let request = val.get("request")?;
    if request.get("subtype").and_then(Value::as_str) != Some("can_use_tool") {
        return None;
    }
    let tool_name = request
        .get("tool_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let tool_input = request.get("input").cloned().unwrap_or_else(|| json!({}));
    Some(ClaudeCanUseToolRequest {
        request_id,
        tool_name,
        tool_input,
    })
}

pub fn build_claude_control_response(
    request_id: &str,
    tool_input: &Value,
    verdict: &ToolApprovalVerdict,
) -> String {
    let inner = match verdict {
        ToolApprovalVerdict::Allow => json!({
            "behavior": "allow",
            "updatedInput": tool_input,
        }),
        ToolApprovalVerdict::Deny { message } | ToolApprovalVerdict::DeniedByUser { message } => {
            json!({
                "behavior": "deny",
                "message": message,
            })
        }
        ToolApprovalVerdict::Cancelled => json!({
            "behavior": "deny",
            "message": "Turn cancelled",
            "interrupt": true,
        }),
    };
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": inner,
        }
    })
    .to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopTaskWireOutcome {
    Success,
    AlreadyFinished,
    NotFound,
    Error,
    Disconnected,
}

pub struct StopTaskCommand {
    pub request_id: String,
    pub task_id: String,
    pub response_timeout: Duration,
    pub reply_tx: oneshot::Sender<StopTaskWireOutcome>,
}

pub struct SubagentControlReceiver {
    pub cmd_rx: mpsc::Receiver<StopTaskCommand>,
    pub stdin_alive: Arc<AtomicBool>,
}

pub fn build_claude_stop_task_request(request_id: &str, task_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": {
            "subtype": "stop_task",
            "task_id": task_id,
        }
    })
    .to_string()
}

pub fn parse_claude_control_response(val: &Value) -> Option<(&str, StopTaskWireOutcome)> {
    if val.get("type").and_then(Value::as_str) != Some("control_response") {
        return None;
    }
    let response = val.get("response")?.as_object()?;
    let request_id = response
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let outcome = match response.get("subtype").and_then(Value::as_str) {
        Some("success") => StopTaskWireOutcome::Success,
        _ => StopTaskWireOutcome::Error,
    };
    Some((request_id, outcome))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryOutcome {
    NotSent,
    Rejected,
    Unsure,
    Delivered,
}

pub struct DeliveryRequest {
    pub id: String,
    pub text: String,
    pub deadline: tokio::time::Instant,
    reply: Option<oneshot::Sender<DeliveryOutcome>>,
    fallback: DeliveryOutcome,
}

impl DeliveryRequest {
    pub fn new(id: String, text: String) -> (Self, oneshot::Receiver<DeliveryOutcome>) {
        let (reply, rx) = oneshot::channel();
        (
            Self {
                id,
                text,
                deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                reply: Some(reply),
                fallback: DeliveryOutcome::NotSent,
            },
            rx,
        )
    }

    pub fn begin_write(&mut self) -> bool {
        if tokio::time::Instant::now() >= self.deadline {
            return false;
        }
        self.fallback = DeliveryOutcome::Unsure;
        true
    }

    pub fn settle(mut self, outcome: DeliveryOutcome) {
        self.fallback = outcome;
    }
}

impl Drop for DeliveryRequest {
    fn drop(&mut self) {
        if let Some(tx) = self.reply.take() {
            let _ = tx.send(self.fallback);
        }
    }
}

pub type DeliverySender = mpsc::Sender<DeliveryRequest>;
pub type DeliveryReceiver = mpsc::Receiver<DeliveryRequest>;

pub async fn receive_delivery(rx: &mut Option<DeliveryReceiver>) -> Option<DeliveryRequest> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}
