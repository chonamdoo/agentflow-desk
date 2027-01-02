use std::time::Duration;

use af_desk_db::workflow_trials::MODEL_STEP_TIMEOUT_MS;
use serde_json::{Value, json};

use super::model::{Source, call};
use super::types::WorkflowStepExecutionRequest;
use crate::bot_chat_runner::BotChatRuntime;

pub(super) async fn propose(
    rt: &BotChatRuntime,
    req: &WorkflowStepExecutionRequest,
    body: &str,
    history: &[Value],
) -> Result<String, &'static str> {
    let session = format!(
        "wf-repair-{}-{}-{}",
        req.workflow_run_id, req.step_index, req.generation
    );
    let task = json!({"kind":"ai","goalPrompt":"Repair only the broken URL destinations in the body. Each history entry lists one-based link positions and HTTP statuses. Use the last entry. Keep every character outside the URLs and every link. Return one JSON object with the full body string under body."});
    let (value, _) = call(
        rt,
        Source::Repair(req),
        &task,
        &json!({"session":session,"history":history,"body":body}),
        &session,
        Duration::from_millis(MODEL_STEP_TIMEOUT_MS as u64),
        None,
    )
    .await
    .map_err(|code| {
        if code == "workflow_invalid_output" {
            "invariant_violation"
        } else {
            code
        }
    })?;
    value["body"]
        .as_str()
        .map(str::to_owned)
        .ok_or("invariant_violation")
}
