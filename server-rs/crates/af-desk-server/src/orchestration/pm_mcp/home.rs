use super::*;
use crate::orchestration::fleet_projector::{FLEET_TRIAGE_SCHEMA, TriagePageRequest};
use crate::routes_batch3::sessions_inbox_orch::{EnvRoleWakePort, dispatch_error_pair};

pub(super) const TOOLS: [&str; 2] = ["get_all_status", "message_pm"];
pub(super) const MESSAGE_SCHEMA: &str = "afdesk.home-message-pm/1";

pub(super) fn definitions() -> Vec<Value> {
    let row = object_schema(
        json!({
            "category": out_string(), "project_id": out_string(), "run_id": out_string(),
            "summary": out_string(), "truncated": {"type":"boolean"},
        }),
        &["category", "project_id", "run_id", "summary", "truncated"],
    );
    vec![
        tool_descriptor(
            "get_all_status",
            "Read a page of exceptions across registered projects.",
            ToolAnnotations::read_only(),
            object_schema(
                json!({"cursor": string_schema("Continuation cursor.",4096), "projectId": string_schema("Filter to this project.",MAX_ID_LEN)}),
                &[],
            ),
            FLEET_TRIAGE_SCHEMA,
            object_schema(
                json!({"rows":{"type":"array","items":row},"total":{"type":"integer"},"cursor":out_nullable_string()}),
                &["rows", "total", "cursor"],
            ),
        ),
        tool_descriptor(
            "message_pm",
            "Pass the user's request to an existing project PM.",
            ToolAnnotations::local_write(false),
            object_schema(
                json!({"projectId":string_schema("User-selected project.",MAX_ID_LEN),"message":string_schema("Exact original user message from this Home turn.",MAX_MESSAGE_LEN)}),
                &["projectId", "message"],
            ),
            MESSAGE_SCHEMA,
            object_schema(
                json!({"sessionId":out_string(),"noSpawn":{"type":"boolean"},"turnNo":{"type":"integer"}}),
                &["sessionId", "noSpawn", "turnNo"],
            ),
        ),
    ]
}

pub(super) async fn call(
    shared: &PmShared,
    port: &EnvRoleWakePort,
    name: &str,
    args: &Map<String, Value>,
) -> Result<Value, PmToolError> {
    if name == "get_all_status" {
        reject_unknown_keys(args, &["cursor", "projectId"])?;
        shared.reserve_read()?;
        let request = TriagePageRequest {
            project_id: opt_str(args, "projectId", MAX_ID_LEN)?,
            cursor: opt_str(args, "cursor", 4096)?,
            max_bytes: PM_MCP_OUTPUT_LIMIT_BYTES - 512,
            ..Default::default()
        };
        let page = crate::orchestration::fleet_runtime::home_triage_page(
            port.state.orchestration(),
            &request,
        )
        .map_err(|err| PmToolError::invalid(err.to_string()))?;
        let rows: Vec<_> = page.rows.into_iter().map(|row| json!({
            "project_id":row.project_id,"run_id":redact_field(row.run_id),"category":row.category,"summary":redact_field(row.summary),"truncated":row.truncated,
        })).collect();
        return Ok(json!({"total":page.total,"rows":rows,"cursor":page.cursor}));
    }
    reject_unknown_keys(args, &["projectId", "message"])?;
    let project_id = req_str(args, "projectId", MAX_ID_LEN)?;
    let message = args
        .get("message")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty() && text.len() <= MAX_MESSAGE_LEN)
        .ok_or_else(|| {
            PmToolError::invalid(format!(
                "`message` must contain text and be at most {MAX_MESSAGE_LEN} bytes"
            ))
        })?;
    let parent = crate::orchestration::role_wake::TurnWake {
        grant: shared.turn.grant.clone(),
        user_turn_id: shared.turn.user_turn_id.clone(),
    };
    let lock = port.state.session_lock(&shared.turn.session_id);
    let _guard = lock.lock().await;
    if port
        .state
        .orchestration()
        .fleet
        .with_projector(|p| p.hold_gate().is_active())
    {
        return Err(PmToolError::new(
            "global_hold_active",
            "Global hold is active",
        ));
    }
    let wake = crate::orchestration::role_wake::relay_to_existing_pm(
        port,
        &port.db,
        &parent,
        shared.turn.session_id.clone(),
        project_id,
        message.to_owned(),
    )
    .await
    .map_err(|err| {
        let (code, msg) = dispatch_error_pair(err);
        PmToolError::new(code, msg)
    })?;
    Ok(json!({"sessionId":wake.session_id, "noSpawn":true, "turnNo":wake.grant.turn_index()}))
}
