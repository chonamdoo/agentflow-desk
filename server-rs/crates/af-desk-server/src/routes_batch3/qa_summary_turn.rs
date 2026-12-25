use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_desk_db::bot_policy::{ActionTarget, TargetKind, ToolRoute};
use af_desk_db::skill_release::SkillReleaseBinding;
use af_desk_db::write::new_uuid;
use af_desk_db::write_bots::{HostChatTurnInput, ProposeBotToolInput};
use af_desk_db::{DbError, DeskDb};
use af_skill_bundle::qa_summary::{QaSummaryRenderOutcome, render_qa_summary};
use af_skill_bundle::tree::compute_desk_body_v1;
use http::StatusCode;
use serde_json::{Value, json};

use crate::providers::SupportedProvider;

/// Provider capabilities required by text-only QA turn execution (`D15`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderTextOnlyCapabilities {
    pub text_only_one_shot: bool,
}

/// Candidate provider target with declared capabilities for initial attempt or failover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextOnlyProviderTarget {
    pub provider_id: String,
    pub capabilities: ProviderTextOnlyCapabilities,
}

/// Outbound one-shot request passed to text-only model executors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOneShotRequest {
    pub instructions_md: String,
    pub user_prompt: String,
    pub tool_mode: &'static str,
    pub stream: bool,
    pub allowed_mcp_tools: Vec<String>,
    pub optional_mcp_tools: Option<Vec<String>>,
    pub required_capabilities: Vec<&'static str>,
}

/// Proposed host tool invocation emitted by a `proposedAction` request or model executor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedQaToolCall {
    pub tool: String,
    pub args: Value,
    pub caller_action_class: Option<String>,
    pub caller_reversible: Option<bool>,
}

/// Result of a single one-shot model invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOneShotResponse {
    pub prose: String,
    pub tool_call: Option<ProposedQaToolCall>,
}

/// Abstraction over managed one-shot text execution paths (e.g. Claude utility, HTTP text, scripted fakes).
pub trait TextOnlyModelExecutor: Send + Sync {
    fn invoke_one_shot(
        &self,
        target: &TextOnlyProviderTarget,
        request: &ModelOneShotRequest,
    ) -> Result<ModelOneShotResponse, &'static str>;
}

/// Default no-external-network executor used by live local HTTP routes when no model harness is active.
pub struct UnwiredModelExecutor;

impl TextOnlyModelExecutor for UnwiredModelExecutor {
    fn invoke_one_shot(
        &self,
        _target: &TextOnlyProviderTarget,
        _request: &ModelOneShotRequest,
    ) -> Result<ModelOneShotResponse, &'static str> {
        Err("capability_unavailable")
    }
}

pub(crate) fn parse_leading_slash_skill(content: &str) -> Option<&str> {
    let trimmed = content.trim_start();
    let rest = trimmed.strip_prefix("/skill:")?;
    let end = rest
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let name = &rest[..end];
    (!name.is_empty()).then_some(name)
}

/// Harmonized skill selector parser shared by `POST /bots/:id/messages` and `POST /bots/:id/runs` (`D18`).
pub fn parse_turn_skill_selection(
    body: &Value,
    content: &str,
) -> Result<Option<String>, (StatusCode, &'static str, String)> {
    let body_skill = body
        .get("skillName")
        .or_else(|| body.get("skill_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let slash_skill = parse_leading_slash_skill(content);

    match (body_skill, slash_skill) {
        (Some(b), Some(s)) if b != s => Err((
            StatusCode::BAD_REQUEST,
            "skill_mismatch",
            format!("Conflicting skillName '{b}' and /skill:{s}"),
        )),
        (Some(b), _) => Ok(Some(b.to_string())),
        (None, Some(s)) => Ok(Some(s.to_string())),
        (None, None) => Ok(None),
    }
}

/// Returns true if a turn carries flags incompatible with interactive QA chat mode (`D18`).
pub fn is_non_chat_mode(is_runs_route: bool, body: &Value, content: &str) -> bool {
    let dry_run_flag = body.get("dryRun").and_then(Value::as_bool) == Some(true)
        || body.get("dry_run").and_then(Value::as_bool) == Some(true)
        || content.trim_start().starts_with("/dry-run");
    let media_flag = body
        .get("mediaExecution")
        .or_else(|| body.get("media"))
        .is_some_and(|v| v.as_bool() == Some(true) || v.is_object());
    let coding_flag = body
        .get("codingDelegation")
        .or_else(|| body.get("coding_delegation"))
        .is_some_and(|v| v.as_bool() == Some(true) || v.is_object());
    let non_chat_run_mode =
        is_runs_route && body.get("mode").and_then(Value::as_str) != Some("chat");

    dry_run_flag || media_flag || coding_flag || non_chat_run_mode
}

/// Resolves whether a provider harness supports text-only one-shot execution (`D15`).
pub fn provider_capabilities_for_harness(harness: &str) -> ProviderTextOnlyCapabilities {
    let text_only_one_shot = SupportedProvider::from_id(harness)
        .is_ok_and(|provider| provider.descriptor().capabilities.text_only_one_shot);
    ProviderTextOnlyCapabilities { text_only_one_shot }
}

/// Loads primary/failover provider targets from the bot's configured binding or preference using read-only SQL.
pub fn resolve_bot_text_only_targets(db: &DeskDb, bot_id: &str) -> Vec<TextOnlyProviderTarget> {
    let harness = db
        .get_active_bot_binding_harness(bot_id)
        .ok()
        .flatten()
        .or_else(|| {
            db.get_bot_provider_preference(bot_id)
                .ok()
                .flatten()
                .and_then(|pref| pref.harness)
                .filter(|h| !h.trim().is_empty())
        })
        .unwrap_or_else(|| "unconfigured".to_string());
    let caps = provider_capabilities_for_harness(&harness);
    vec![TextOnlyProviderTarget {
        provider_id: harness,
        capabilities: caps,
    }]
}

/// Executes a single text-only one-shot call while enforcing `textOnlyOneShot` on every attempt/failover target.
pub fn execute_text_only_one_shot(
    executor: &dyn TextOnlyModelExecutor,
    targets: &[TextOnlyProviderTarget],
    request: &ModelOneShotRequest,
) -> Result<ModelOneShotResponse, &'static str> {
    if request.tool_mode != "none"
        || request.stream
        || !request.allowed_mcp_tools.is_empty()
        || request.optional_mcp_tools.is_some()
        || !request.required_capabilities.contains(&"textOnlyOneShot")
    {
        return Err("invalid_text_only_request");
    }
    if targets.is_empty() {
        return Err("capability_unavailable");
    }
    for target in targets {
        if !target.capabilities.text_only_one_shot {
            return Err("capability_unavailable");
        }
        match executor.invoke_one_shot(target, request) {
            Ok(resp) => return Ok(resp),
            Err("retryable_error") => continue,
            Err(code) => return Err(code),
        }
    }
    Err("capability_unavailable")
}

/// Extracts an optional explicit `proposedAction` payload from request JSON.
pub fn parse_proposed_action(body: &Value) -> Option<ProposedQaToolCall> {
    let obj = body.get("proposedAction")?.as_object()?;
    let tool = obj.get("tool").and_then(Value::as_str)?.trim().to_string();
    if tool.is_empty() {
        return None;
    }
    let args = obj.get("args").cloned().unwrap_or_else(|| json!({}));
    let caller_action_class = obj
        .get("actionClass")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let caller_reversible = obj.get("reversible").and_then(Value::as_bool);
    Some(ProposedQaToolCall {
        tool,
        args,
        caller_action_class,
        caller_reversible,
    })
}

/// Parameters for executing a host-controlled QA summary turn (`§5.7`).
pub struct QaSummaryTurnParams<'a> {
    pub db: &'a Arc<DeskDb>,
    pub bots_root: &'a Path,
    pub bot_id: &'a str,
    pub body: &'a Value,
    pub content: &'a str,
    pub binding: &'a SkillReleaseBinding,
    pub executor: &'a dyn TextOnlyModelExecutor,
    pub override_targets: Option<&'a [TextOnlyProviderTarget]>,
    pub uploads: crate::chat_attachments::PendingUploads,
}

/// Runs the host-controlled QA summary turn (`§5.7`): max 1 text-only call, gate check, scoped read, deterministic render.
pub fn execute_qa_summary_turn(params: QaSummaryTurnParams<'_>) -> Result<Value, DbError> {
    let QaSummaryTurnParams {
        db,
        bots_root,
        bot_id,
        body,
        content,
        binding,
        executor,
        override_targets,
        mut uploads,
    } = params;
    af_desk_db::personal_connections::device::refuse_device_insert_message_id(body)?;
    let client_msg_id = body
        .get("clientMessageId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(cmid) = client_msg_id
        && let Some(dup) = db.lookup_bot_chat_turn_duplicate(bot_id, cmid)?
    {
        return Ok(dup);
    }

    let (actual_body_sha, actual_body_bytes) = compute_desk_body_v1(&binding.instructions_md);
    if actual_body_sha != binding.body_sha256 || actual_body_bytes != binding.instructions_md.len()
    {
        return Err(DbError::Conflict {
            code: "skill_pin_mismatch",
            message: "Skill instructions body digest does not match reviewed release".to_string(),
        });
    }

    let bot_record = db.get_bot(bot_id)?;
    let canonical_bot_id = bot_record
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    let bot_state = bot_record
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("active");
    let global_estop = crate::policy_shadow::read_estop_fail_closed(db);
    if let Err(reason) =
        crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
            host_mode: af_protocol::host_mode::HostMode::Normal,
            estop: global_estop || bot_state == "estopped",
            scope_paused: bot_state == "paused",
            project_paused: false,
        })
    {
        return Err(crate::policy_shadow::stop_deny_db_error(reason));
    }

    let conv_id = match body
        .get("conversationId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(cid) => cid.to_string(),
        None => db.resolve_default_bot_conversation_id(&canonical_bot_id)?,
    };
    let title = body.get("title").and_then(Value::as_str);

    let proposed = parse_proposed_action(body);
    let mut tool_events = Vec::<Value>::new();
    let mut model_calls_made = 0usize;

    let selected_call: Result<Option<ProposedQaToolCall>, &'static str> = match proposed {
        Some(call) => Ok(Some(call)),
        None => {
            let role_block = bot_record
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("assistant");
            let schema_line = "Available tool: get_qa_request(args: {\"requestId\": string}). Respond with a JSON object {\"tool\":\"get_qa_request\",\"args\":{\"requestId\":\"<id>\"}} to inspect a QA request.";
            let instructions_md = format!(
                "Role: {role_block}\n\n{}\n\n{schema_line}",
                binding.instructions_md
            );
            let request = ModelOneShotRequest {
                instructions_md,
                user_prompt: content.to_string(),
                tool_mode: "none",
                stream: false,
                allowed_mcp_tools: Vec::new(),
                optional_mcp_tools: None,
                required_capabilities: vec!["textOnlyOneShot"],
            };
            let targets = match override_targets {
                Some(t) => t.to_vec(),
                None => resolve_bot_text_only_targets(db, &canonical_bot_id),
            };
            struct CountingExecutor<'a> {
                inner: &'a dyn TextOnlyModelExecutor,
                calls: AtomicUsize,
            }
            impl TextOnlyModelExecutor for CountingExecutor<'_> {
                fn invoke_one_shot(
                    &self,
                    target: &TextOnlyProviderTarget,
                    request: &ModelOneShotRequest,
                ) -> Result<ModelOneShotResponse, &'static str> {
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    self.inner.invoke_one_shot(target, request)
                }
            }
            let counting = CountingExecutor {
                inner: executor,
                calls: AtomicUsize::new(0),
            };
            let res = execute_text_only_one_shot(&counting, &targets, &request)
                .map(|resp| resp.tool_call);
            model_calls_made = counting.calls.load(Ordering::SeqCst);
            res
        }
    };

    let render_outcome = match selected_call {
        Err(reason_code) => QaSummaryRenderOutcome::Blocked {
            reason_code: reason_code.to_string(),
        },
        Ok(None) => QaSummaryRenderOutcome::NotInvoked,
        Ok(Some(call)) => {
            let turn_key = format!("qa-{}", new_uuid());
            let target_value = call
                .args
                .get("requestId")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("qa-request")
                .to_string();

            let gate_res = db.evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
                bot_id: &canonical_bot_id,
                run_id: None,
                step_id: None,
                turn_key: &turn_key,
                slot: 0,
                tool_name: &call.tool,
                caller_action_class: call.caller_action_class.as_deref(),
                caller_reversible: call.caller_reversible,
                route: ToolRoute::Host,
                target: ActionTarget {
                    kind: TargetKind::Path,
                    value: target_value,
                    url_sha256: None,
                    element_sha256: None,
                },
                args: &call.args,
                schema_sha256: None,
                tool_manifest_sha256: None,
                credential_id: None,
                amount: None,
                tainted: body
                    .get("tainted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                in_room_handoff: None,
                registered_tools: &[],
                known_recipients: &[],
                scoped_write_external_targets: &[],
                allowed_repos: &[],
                credential_grants: &[],
                chain_authority_ceiling: None,
                channel: body.get("channel").and_then(Value::as_str),
                skill_binding: Some(binding),
            });

            match gate_res {
                Err(DbError::InvalidInput { code, .. }) => {
                    tool_events.push(json!({
                        "tool": call.tool,
                        "skill": format!("{}@{}", binding.skill_id, binding.version),
                        "treePrefix": &binding.tree_sha256[..12],
                        "effect": "deny",
                        "code": code
                    }));
                    QaSummaryRenderOutcome::Blocked {
                        reason_code: code.to_string(),
                    }
                }
                Err(err) => return Err(err),
                Ok(gate) => {
                    let effect = gate.get("effect").and_then(Value::as_str).unwrap_or("deny");
                    let reason_code = gate
                        .get("reasonCode")
                        .and_then(Value::as_str)
                        .unwrap_or("denied")
                        .to_string();

                    if effect != "allow" {
                        tool_events.push(json!({
                            "tool": call.tool,
                            "skill": format!("{}@{}", binding.skill_id, binding.version),
                            "treePrefix": &binding.tree_sha256[..12],
                            "effect": "deny",
                            "code": reason_code
                        }));
                        QaSummaryRenderOutcome::Blocked { reason_code }
                    } else {
                        let recheck = db.resolve_pinned_bot_skill_for_turn(
                            &canonical_bot_id,
                            bots_root,
                            &binding.skill_id,
                        );
                        let valid_live_pin = matches!(
                            recheck,
                            Ok(ref live) if live.release_binding.as_ref().is_some_and(|b| b.tree_sha256 == binding.tree_sha256)
                        );
                        if !valid_live_pin {
                            tool_events.push(json!({
                                "tool": call.tool,
                                "skill": format!("{}@{}", binding.skill_id, binding.version),
                                "treePrefix": &binding.tree_sha256[..12],
                                "effect": "deny",
                                "code": "skill_pin_mismatch"
                            }));
                            QaSummaryRenderOutcome::Blocked {
                                reason_code: "skill_pin_mismatch".to_string(),
                            }
                        } else {
                            let req_id = call
                                .args
                                .get("requestId")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            match db.get_scoped_qa_request_summary_with_stats(
                                &canonical_bot_id,
                                req_id,
                            )? {
                                (Some(summary), _stats) => {
                                    tool_events.push(json!({
                                        "tool": call.tool,
                                        "skill": format!("{}@{}", binding.skill_id, binding.version),
                                        "treePrefix": &binding.tree_sha256[..12],
                                        "effect": "allow",
                                        "ok": true,
                                        "overallVerdict": summary.overall.verdict
                                    }));
                                    QaSummaryRenderOutcome::Summary(summary)
                                }
                                (None, _stats) => {
                                    tool_events.push(json!({
                                        "tool": call.tool,
                                        "skill": format!("{}@{}", binding.skill_id, binding.version),
                                        "treePrefix": &binding.tree_sha256[..12],
                                        "effect": "allow",
                                        "ok": false,
                                        "code": "qa_request_unavailable",
                                        "message": "QA request is unavailable"
                                    }));
                                    QaSummaryRenderOutcome::Unavailable
                                }
                            }
                        }
                    }
                }
            }
        }
    };

    let rendered_content = render_qa_summary(&render_outcome);
    let mut persisted = db.persist_host_controlled_chat_turn_with_hook(
        HostChatTurnInput {
            bot_id: &canonical_bot_id,
            conversation_id: &conv_id,
            client_message_id: client_msg_id,
            title,
            user_content: content,
            assistant_content: &rendered_content,
            tool_events: &tool_events,
        },
        |tx, owner| uploads.stage_bot_tx(tx, owner),
    )?;
    if persisted.get("duplicate").and_then(Value::as_bool) != Some(true) {
        uploads.mark_committed();
        let _ = uploads.publish_committed()?;
    }

    if let Some(obj) = persisted.as_object_mut() {
        obj.insert("qaSummaryRendered".to_string(), Value::Bool(true));
        obj.insert(
            "modelCallsMade".to_string(),
            Value::from(model_calls_made as u64),
        );
        obj.insert(
            "release".to_string(),
            json!(format!("{}@{}", binding.skill_id, binding.version)),
        );
    }
    Ok(persisted)
}

/// Evaluates an isolated `proposedAction` without any skill release binding (`X3`).
pub fn gate_unbound_proposed_action(
    db: &DeskDb,
    bot_id: &str,
    call: &ProposedQaToolCall,
    channel: Option<&str>,
) -> Result<Option<Value>, DbError> {
    let res = db.evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
        bot_id,
        run_id: None,
        step_id: None,
        turn_key: &format!("unbound-{}", new_uuid()),
        slot: 0,
        tool_name: &call.tool,
        caller_action_class: call.caller_action_class.as_deref(),
        caller_reversible: call.caller_reversible,
        route: ToolRoute::Host,
        target: ActionTarget {
            kind: TargetKind::Path,
            value: call
                .args
                .get("requestId")
                .and_then(Value::as_str)
                .unwrap_or("qa-request")
                .to_string(),
            url_sha256: None,
            element_sha256: None,
        },
        args: &call.args,
        schema_sha256: None,
        tool_manifest_sha256: None,
        credential_id: None,
        amount: None,
        tainted: false,
        in_room_handoff: None,
        registered_tools: &[],
        known_recipients: &[],
        scoped_write_external_targets: &[],
        allowed_repos: &[],
        credential_grants: &[],
        chain_authority_ceiling: None,
        channel,
        skill_binding: None,
    })?;
    Ok(Some(res))
}
