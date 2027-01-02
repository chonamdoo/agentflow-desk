use crate::workflow_link_transport::status;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

use super::bounded_repair;
use super::model::check_link_scope;
use super::types::{WorkflowStepExecutionRequest, WorkflowStepResult, WorkflowStepRunError};
use crate::bot_chat_runner::BotChatRuntime;
use crate::workflow_trial::links::{Check, ERROR};

async fn execute(
    rt: &BotChatRuntime,
    req: &WorkflowStepExecutionRequest,
    goal: &Value,
) -> Result<Value, &'static str> {
    let repair = goal["kind"] == "bounded_repair";
    let guard = || check_link_scope(rt, req, repair);
    guard()?;
    let mut check = Check::new(
        &goal["operation"],
        goal["handedState"].as_object().ok_or(ERROR)?,
    )?;
    let mut body = check.body.to_owned();
    let mut history = Vec::new();
    loop {
        let targets = check.targets(&body)?;
        let bad = timeout(Duration::from_secs(15), async {
            let mut bad = Vec::new();
            let mut failures = Vec::new();
            for (index, raw) in targets.into_iter().enumerate() {
                let response = status(rt, raw, &guard).await?;
                if check.record_status(index, raw, response)? {
                    bad.push(raw);
                    failures.push(json!({"link":index+1,"status":response}));
                }
            }
            history.push(json!({"broken":failures}));
            Ok::<_, &'static str>(bad)
        })
        .await
        .map_err(|_| ERROR)??;
        guard()?;
        if let Some(output) = check.result(&body, &bad)? {
            return Ok(output);
        }
        body = bounded_repair::propose(rt, req, &body, &history).await?;
        guard()?;
    }
}

pub(super) async fn run(
    rt: &BotChatRuntime,
    req: &WorkflowStepExecutionRequest,
    goal: &Value,
) -> Result<WorkflowStepResult, WorkflowStepRunError> {
    execute(rt, req, goal)
        .await
        .map(|out| WorkflowStepResult::ai(req.generation, "Link verification completed", out))
        .map_err(|code| match code {
            "trial_timeout" => WorkflowStepRunError::uncertain("turn_timeout", "Repair timed out"),
            _ => WorkflowStepRunError::deterministic(code, "Link verification stopped"),
        })
}
