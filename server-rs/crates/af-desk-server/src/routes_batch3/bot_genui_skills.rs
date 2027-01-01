use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write::new_uuid;
use af_protocol::a2ui_express::{
    is_forbidden_component_name, is_forbidden_title, is_privileged_action_name,
    is_rejected_catalog_component,
};
use af_protocol::a2ui_templates::{
    compile_choice_picker_a2ui_express, compile_form_a2ui_express,
    compile_preview_card_a2ui_express, compile_progress_group_a2ui_express,
    compile_table_a2ui_express, compile_toggle_group_a2ui_express,
    has_conflicting_non_empty_body_containers, has_forbidden_trust_field_key_in_value,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::batch1_context::db_error_response;
use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, apply_direct_turn_options, prepare_bot_chat_turn,
    prepare_direct_chat_turn, resolve_account_runtime_env, spawn_bot_chat_turn,
};
use crate::chat_attachments::PendingUploads;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::providers::{
    AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
    SupportedProvider, TurnInstructions, TurnRequest,
    display_text::{OneShotTextWatch, one_shot_text_effort},
    drivers::{ProviderCli, TurnHandles, run_turn_with_evidence},
};
use crate::routes_batch3::qa_summary_turn::{
    ModelOneShotRequest, ModelOneShotResponse, ProposedQaToolCall, QaSummaryTurnParams,
    TextOnlyModelExecutor, TextOnlyProviderTarget, execute_qa_summary_turn, is_non_chat_mode,
    parse_turn_skill_selection, provider_capabilities_for_harness,
};
use crate::routes_batch3::{Batch3Context, Batch3State};
use crate::routes_wave0::json_response_opts;
use crate::session_runner::{ToolProfile, TurnPermissionPolicy};
use crate::workspace_isolation::{ensure_bot_workspace_dir, planned_bot_workspace_dir};

const ONE_SHOT_TIMEOUT: Duration = Duration::from_secs(45);

fn is_forbidden_genui_action_name(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "approve" | "deny" | "reject" | "bypass" | "execute_approval"
    ) || is_privileged_action_name(raw)
}

fn check_bot_genui_metadata(body: &Value) -> Result<(), String> {
    if !body.is_object() {
        return Err("GenUI block must be a JSON object".to_string());
    }
    if has_forbidden_trust_field_key_in_value(body) {
        return Err("GenUI block must not contain forged trust fields".to_string());
    }
    if crate::session_genui::has_unredacted_secret_object_key(body) {
        return Err("GenUI block must not contain secret object keys".to_string());
    }
    for path in crate::decision_evidence::GENUI_CONTAINER_PATHS {
        let mut cur = body;
        let mut found = true;
        for segment in path {
            if let Some(next) = cur.as_object().and_then(|m| m.get(*segment)) {
                cur = next;
            } else {
                found = false;
                break;
            }
        }
        if !found {
            continue;
        }
        let Some(map) = cur.as_object() else {
            continue;
        };
        for key in ["kind", "componentType"] {
            if let Some(raw_kind) = map.get(key).and_then(Value::as_str) {
                let trimmed = raw_kind.trim();
                if !trimmed.is_empty()
                    && (is_rejected_catalog_component(trimmed)
                        || is_forbidden_component_name(trimmed))
                {
                    return Err(format!("GenUI block kind '{trimmed}' is forbidden"));
                }
            }
        }
        for key in ["title", "subtitle", "header", "heading"] {
            if let Some(text) = map.get(key).and_then(Value::as_str)
                && is_forbidden_title(text)
            {
                return Err(
                    "GenUI block title must not imitate host verification chrome".to_string(),
                );
            }
        }
    }
    Ok(())
}

const BOT_FLAT_BODY_KEYS: [&str; 10] = [
    "fields",
    "options",
    "items",
    "toggles",
    "progress",
    "progressItems",
    "columns",
    "tableHeaders",
    "rows",
    "tableRows",
];

const BOT_FLAT_PREVIEW_SCALAR_KEYS: [&str; 6] = [
    "previewTitle",
    "previewSubtitle",
    "previewUrl",
    "imageUrl",
    "src",
    "url",
];

fn has_flat_legacy_body_in_block(body: &Value) -> bool {
    for path in crate::decision_evidence::GENUI_CONTAINER_PATHS {
        let mut cur = body;
        let mut found = true;
        for segment in path {
            if let Some(next) = cur.as_object().and_then(|m| m.get(*segment)) {
                cur = next;
            } else {
                found = false;
                break;
            }
        }
        if !found {
            continue;
        }
        let Some(map) = cur.as_object() else {
            continue;
        };
        for key in BOT_FLAT_BODY_KEYS {
            if map
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|arr| !arr.is_empty())
            {
                return true;
            }
        }
        if map
            .get("preview")
            .and_then(Value::as_object)
            .is_some_and(|obj| !obj.is_empty())
        {
            return true;
        }
        for key in BOT_FLAT_PREVIEW_SCALAR_KEYS {
            if map
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            {
                return true;
            }
        }
    }
    false
}

fn take_bot_genui_express_source(body: &mut Value) -> Result<Option<(String, bool)>, String> {
    let mut found: Option<(String, bool)> = None;
    let extract_from = |map: &mut serde_json::Map<String, Value>,
                        in_content: bool,
                        found: &mut Option<(String, bool)>|
     -> Result<(), String> {
        for key in ["express", "a2uiExpress"] {
            if let Some(val) = map.remove(key) {
                let Some(src) = val.as_str() else {
                    return Err(format!("GenUI '{key}' must be an A2UI Express string"));
                };
                if found.is_some() {
                    return Err("GenUI block must not contain multiple Express sources".to_string());
                }
                *found = Some((src.to_string(), in_content));
            }
        }
        Ok(())
    };
    if let Some(root) = body.as_object_mut() {
        extract_from(root, false, &mut found)?;
        if let Some(payload) = root.get_mut("payload").and_then(Value::as_object_mut) {
            extract_from(payload, false, &mut found)?;
        }
        if let Some(content) = root.get_mut("content").and_then(Value::as_object_mut) {
            extract_from(content, true, &mut found)?;
            if let Some(payload) = content.get_mut("payload").and_then(Value::as_object_mut) {
                extract_from(payload, true, &mut found)?;
            }
        }
    }
    Ok(found)
}

fn attach_bot_genui_surface(body: &mut Value, surface: Value, prefer_content: bool) {
    let Some(root) = body.as_object_mut() else {
        return;
    };
    if let Some(content) = root.get_mut("content").and_then(Value::as_object_mut) {
        content.insert("a2ui".to_string(), surface);
    } else if prefer_content {
        root.insert("content".to_string(), json!({ "a2ui": surface }));
    } else {
        root.insert("a2ui".to_string(), surface);
    }
}

fn compile_and_validate_bot_genui_surface(body: &mut Value, block_id: &str) -> Result<(), String> {
    check_bot_genui_metadata(body)?;
    if has_conflicting_non_empty_body_containers(body) {
        return Err(
            "GenUI block must not declare conflicting body arrays across nested containers"
                .to_string(),
        );
    }
    if let Some((source, _in_content)) = take_bot_genui_express_source(body)? {
        if !matches!(
            crate::session_genui::inspect_bot_model_surfaces(body),
            crate::session_genui::BotModelSurfaceCheck::Absent
        ) {
            return Err(
                "GenUI block must not mix Express source with raw A2UI surfaces".to_string(),
            );
        }
        if has_flat_legacy_body_in_block(body) {
            return Err(
                "GenUI block must not mix Express source with flat legacy body fields".to_string(),
            );
        }
        let Some(surface) = crate::session_genui::compile_express_source_surface(&source, block_id)
        else {
            return Err(
                "GenUI A2UI Express source failed compilation or policy validation".to_string(),
            );
        };
        attach_bot_genui_surface(body, surface, true);
        return Ok(());
    }

    match crate::session_genui::inspect_bot_model_surfaces(body) {
        crate::session_genui::BotModelSurfaceCheck::Valid => {
            if has_flat_legacy_body_in_block(body) {
                return Err(
                    "GenUI block must not mix an A2UI surface with flat legacy body fields"
                        .to_string(),
                );
            }
            return Ok(());
        }
        crate::session_genui::BotModelSurfaceCheck::Invalid(msg) => return Err(msg.to_string()),
        crate::session_genui::BotModelSurfaceCheck::Absent => {}
    }

    let kind = body
        .as_object()
        .and_then(crate::decision_evidence::genui_block_kind);
    let compiled = match kind.as_deref() {
        Some("choice_list") => compile_choice_picker_a2ui_express(block_id, body),
        Some("form") => compile_form_a2ui_express(block_id, body),
        Some("toggle_group") => compile_toggle_group_a2ui_express(block_id, body),
        Some("table") => compile_table_a2ui_express(block_id, body),
        Some("preview_card") => compile_preview_card_a2ui_express(block_id, body),
        Some("progress_group") => compile_progress_group_a2ui_express(block_id, body),
        _ => Ok(None),
    };
    match compiled {
        Ok(Some(surface)) => {
            attach_bot_genui_surface(body, surface, false);
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(err) => Err(format!("GenUI block failed A2UI Express validation: {err}")),
    }
}

fn extract_genui_submit_values(
    body: &Value,
) -> Result<Value, (StatusCode, &'static str, &'static str)> {
    if let Some(action) = body.get("action") {
        let action_name = action
            .get("name")
            .or_else(|| action.get("event").and_then(|ev| ev.get("name")))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !action_name.is_empty() && is_forbidden_genui_action_name(action_name) {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_genui_submit",
                "Action name must not mimic an approval decision",
            ));
        }
    }

    if let Some(values) = body.get("values").filter(|v| v.is_object()) {
        return Ok(values.clone());
    }
    if let Some(ctx_obj) = body
        .get("action")
        .and_then(|a| {
            a.get("context")
                .or_else(|| a.get("event").and_then(|e| e.get("context")))
        })
        .filter(|v| v.is_object())
    {
        return Ok(ctx_obj.clone());
    }
    Err((
        StatusCode::BAD_REQUEST,
        "invalid_genui_submit",
        "Expected { values: { ... } }",
    ))
}

pub async fn handle_bot_genui_route(
    bot_id: String,
    tail: &str,
    method: &Method,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if tail == "genui" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            return Some(
                match run_db(ctx.db, move |db| db.list_bot_genui_blocks(&bid)).await {
                    Ok(items) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "blocks": items }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                },
            );
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let lookup = bot_id.clone();
            let data_dir_owned = ctx.data_dir.to_path_buf();
            let block_project_id = crate::triangulation::runtime::genui_block_project_id(&body);
            let block_project_id_for_ws = block_project_id.clone();
            let (bot_id, root) = match run_db(ctx.db, move |db| {
                let bot = db.get_bot(&lookup)?;
                let canonical = bot["botId"].as_str().unwrap_or(&lookup).to_string();
                if bot.get("state").and_then(Value::as_str) == Some("archived") {
                    return Err(af_desk_db::DbError::Conflict {
                        code: "bot_archived",
                        message: format!("Bot {canonical} is archived"),
                    });
                }
                let root = match block_project_id.as_deref() {
                    Some(pid) => crate::triangulation::runtime::registered_repo_root(db, Some(pid)),
                    None => db
                        .resolve_bot_project_dir(&canonical)
                        .ok()
                        .flatten()
                        .or_else(|| Some(planned_bot_workspace_dir(&data_dir_owned, &canonical))),
                };
                Ok((canonical, root))
            })
            .await
            {
                Ok(resolved) => resolved,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let block_id = body
                .get("blockId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            if let Err(msg) = check_bot_genui_metadata(&body) {
                return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_genui_block", &msg));
            }
            if let Some(obj) = body.as_object_mut() {
                obj.insert("blockId".into(), Value::String(block_id.clone()));
                obj.insert("botId".into(), Value::String(bot_id.clone()));
                obj.entry("status").or_insert_with(|| json!("open"));
            }
            let normalization = crate::decision_evidence::normalize_genui_block_agent_input(
                &mut body,
                &crate::agy_routing::redact_clean_text,
            );
            let conversation = crate::conversation_grounding::ConversationScope::bot(
                Arc::clone(ctx.db),
                &bot_id,
                body.get("conversationId").and_then(Value::as_str),
            );
            let grounding =
                crate::decision_grounding::ground_genui_block_in(root, conversation, &mut body)
                    .await;
            crate::session_genui::redact_block_strings(&mut body);
            if let Err(msg) = compile_and_validate_bot_genui_surface(&mut body, &block_id) {
                return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_genui_block", &msg));
            }
            let metrics_enabled = crate::decision_metrics::is_enabled();
            let metrics = metrics_enabled
                .then(|| {
                    crate::decision_metrics::CardMetrics::from_block(
                        &body,
                        &normalization,
                        &grounding,
                    )
                })
                .flatten();
            let bid = bot_id.clone();
            return Some(
                match run_db(ctx.db, move |db| {
                    let stored = db.create_bot_genui_block(&bid, &body)?;
                    if let Some(metrics) = metrics
                        && let Some(block_id) = stored.get("blockId").and_then(Value::as_str)
                    {
                        crate::decision_metrics::record_card_created(
                            db,
                            metrics_enabled,
                            crate::decision_metrics::SURFACE_BOT,
                            &bid,
                            block_id,
                            metrics,
                        );
                    }
                    Ok(stored)
                })
                .await
                {
                    Ok(stored) => {
                        let ws_c = crate::triangulation::runtime::build_genui_ws_content(&stored);
                        let mut ws_p = json!({
                            "blockId": stored.get("blockId").and_then(Value::as_str).unwrap_or(&block_id),
                            "botId": bot_id,
                            "runId": stored["runId"],
                            "status": stored["status"].as_str().unwrap_or("open"),
                            "content": ws_c,
                            "updatedAt": chrono::Utc::now().to_rfc3339(),
                        });
                        if let Some(pid) =
                            crate::triangulation::runtime::genui_block_project_id(&stored)
                                .or(block_project_id_for_ws)
                            && let Some(obj) = ws_p.as_object_mut()
                        {
                            obj.insert("projectId".to_string(), Value::String(pid));
                        }
                        ctx.realtime.publish_ephemeral_event(
                            "bot.genui_block",
                            Some(bot_id.clone()),
                            None,
                            ws_p,
                        );
                        json_response_opts(StatusCode::CREATED, &stored, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                },
            );
        }
        return None;
    }

    let genui_rest = tail.strip_prefix("genui/")?;
    if let Some(block_id) = genui_rest.strip_suffix("/triangulate")
        && !block_id.is_empty()
        && !block_id.contains('/')
        && *method == Method::POST
    {
        return Some(
            crate::triangulation::handle_bot_genui_triangulate(
                &bot_id,
                block_id,
                &ctx.as_triangulation(),
            )
            .await,
        );
    }

    if let Some(block_id) = genui_rest.strip_suffix("/submit")
        && !block_id.is_empty()
        && !block_id.contains('/')
        && *method == Method::POST
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let values = match extract_genui_submit_values(&body) {
            Ok(v) => v,
            Err((status, code, msg)) => return Some(ctx.err(status, code, msg)),
        };
        let bid = bot_id.clone();
        let blk_id = block_id.to_string();
        let actor = ctx.actor.to_string();
        let metrics_enabled = crate::decision_metrics::is_enabled();
        let res = run_db(ctx.db, move |db| {
            let record = db.submit_bot_genui_block(&bid, &blk_id, &values, &actor)?;
            if metrics_enabled
                && let Ok(Some(block)) = db.get_bot_genui_block(&record.bot_id, &record.block_id)
            {
                crate::decision_metrics::record_bot_selection(
                    db,
                    metrics_enabled,
                    &record.bot_id,
                    &record.block_id,
                    &block,
                    &record.values,
                );
            }
            Ok(record)
        })
        .await;
        return Some(match res {
            Ok(record) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                let aid = &record.approval_id;
                json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "blockId": record.block_id,
                        "approvalId": aid,
                        "cardId": format!("apr:{aid}"),
                        "runId": record.run_id,
                        "actionClass": "write_external",
                        "payloadSha256": record.payload_sha256,
                        "policyEpoch": record.policy_epoch,
                        "expiresAt": record.expires_at,
                        "values": record.values,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if !genui_rest.is_empty() && !genui_rest.contains('/') && *method == Method::GET {
        let bid = bot_id.clone();
        let blk = genui_rest.to_string();
        let res = run_db(ctx.db, move |db| db.get_bot_genui_block(&bid, &blk)).await;
        return Some(match res {
            Ok(Some(block)) => {
                json_response_opts(StatusCode::OK, &block, ctx.csp_host, ctx.skip_csp)
            }
            Ok(None) => ctx.err(
                StatusCode::NOT_FOUND,
                "block_not_found",
                "GenUI block not found",
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    None
}

fn format_genui_submission_prompt(title: &str, block_id: &str, values: &Value) -> String {
    let ordered: BTreeMap<&str, String> = values
        .as_object()
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| match v {
                    Value::String(s) => (k.as_str(), s.clone()),
                    other => (k.as_str(), other.to_string()),
                })
                .collect()
        })
        .unwrap_or_default();
    let lines: Vec<String> = ordered
        .into_iter()
        .map(|(k, v)| format!("- {k}: {v}"))
        .collect();
    let trimmed_title = title.trim();
    let header = if trimmed_title.is_empty() {
        format!("[Owner form submission ({block_id})]")
    } else {
        format!("[Owner form submission \"{trimmed_title}\" ({block_id})]")
    };
    if lines.is_empty() {
        header
    } else {
        format!("{header}\n{}", lines.join("\n"))
    }
}

pub async fn handle_genui_approval_outcome(
    bot_id: &str,
    approval_id: &str,
    decision: &str,
    result_payload: &mut Value,
    ctx: &Batch3Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let b1 = ctx.as_batch1();
    let bid = bot_id.to_string();
    let aid = approval_id.to_string();
    if decision == "deny" {
        run_db(ctx.db, move |db| {
            db.mark_genui_submission_cancelled_for_approval(&bid, &aid)
        })
        .await
        .map_err(|err| Box::new(db_error_response(err, &b1)))?;
        return Ok(());
    }
    if decision != "approve" {
        return Ok(());
    }
    let Some(delivery) = run_db(ctx.db, move |db| {
        db.consume_genui_submission_for_approval(&bid, &aid)
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &b1)))?
    else {
        return Ok(());
    };

    let prompt =
        format_genui_submission_prompt(&delivery.title, &delivery.block_id, &delivery.values);
    let mut body = json!({
        "clientMessageId": format!("genui-submit:{}", delivery.approval_id),
        "content": prompt,
    });
    if let Some(conv_id) = delivery
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert(
            "conversationId".to_string(),
            Value::String(conv_id.to_string()),
        );
    }
    let delivery_bot_id = delivery.bot_id;
    let delivery_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let requester_scope = crate::routes_batch3::request_read_scope(ctx);
    let (_payload, maybe_turn) = run_db(ctx.db, move |db| {
        let (p, mut t) = prepare_bot_chat_turn(db, &delivery_bot_id, &body, BotChatOrigin::Direct)?;
        if let Some(turn) = t.as_mut() {
            turn.elevation_grant = delivery_grant;
            turn.initiator_kind = af_desk_db::UsageInitiatorKind::from_grant(delivery_grant);
            turn.set_requester_project_scope(requester_scope);
        }
        Ok((p, t))
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &b1)))?;
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    if let Some(turn) = maybe_turn {
        spawn_bot_chat_turn(
            BotChatRuntime {
                db: ctx.db.clone(),
                state: ctx.state.bot.clone(),
                realtime: ctx.realtime.clone(),
                data_dir: ctx.data_dir.to_path_buf(),
            },
            turn,
        );
    }

    if let Some(obj) = result_payload.as_object_mut() {
        obj.insert("genuiDelivered".to_string(), Value::Bool(true));
        obj.insert("genuiRunId".to_string(), Value::String(delivery.run_id));
        obj.insert("genuiBlockId".to_string(), Value::String(delivery.block_id));
    }
    Ok(())
}

pub struct HostTextOnlyModelExecutor {
    pub db: Arc<DeskDb>,
    pub state: Arc<Batch3State>,
    pub data_dir: PathBuf,
    pub bot_id: String,
    pub account_id: Option<String>,
}

fn parse_tool_call_from_json_value(val: &Value) -> Option<ProposedQaToolCall> {
    let obj = val.as_object()?;
    let tool = obj
        .get("tool")
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if tool.is_empty() {
        return None;
    }
    let args = obj
        .get("args")
        .or_else(|| obj.get("arguments"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    Some(ProposedQaToolCall {
        tool,
        args,
        caller_action_class: obj
            .get("actionClass")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        caller_reversible: obj.get("reversible").and_then(Value::as_bool),
    })
}

pub fn parse_proposed_tool_call_from_text(text: &str) -> Option<ProposedQaToolCall> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(call) = parse_tool_call_from_json_value(&val)
    {
        return Some(call);
    }

    let mut rest = trimmed;
    while let Some(fence_start) = rest.find("```") {
        let after_ticks = &rest[fence_start + 3..];
        let Some(nl) = after_ticks.find('\n') else {
            break;
        };
        let after_lang = &after_ticks[nl + 1..];
        let Some(fence_end) = after_lang.find("```") else {
            break;
        };
        let block = after_lang[..fence_end].trim();
        if let Ok(val) = serde_json::from_str::<Value>(block)
            && let Some(call) = parse_tool_call_from_json_value(&val)
        {
            return Some(call);
        }
        rest = &after_lang[fence_end + 3..];
    }

    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}'))
        && start < end
        && let Ok(val) = serde_json::from_str::<Value>(&trimmed[start..=end])
        && let Some(call) = parse_tool_call_from_json_value(&val)
    {
        return Some(call);
    }

    None
}

impl TextOnlyModelExecutor for HostTextOnlyModelExecutor {
    fn invoke_one_shot(
        &self,
        target: &TextOnlyProviderTarget,
        request: &ModelOneShotRequest,
    ) -> Result<ModelOneShotResponse, &'static str> {
        if !provider_capabilities_for_harness(&target.provider_id).text_only_one_shot {
            return Err("capability_unavailable");
        }
        self.invoke_guarded(target, request, None, None)
    }
}

impl HostTextOnlyModelExecutor {
    pub(crate) fn invoke_guarded(
        &self,
        target: &TextOnlyProviderTarget,
        request: &ModelOneShotRequest,
        launch_gate: Option<&crate::providers::drivers::LaunchGate<'_>>,
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<ModelOneShotResponse, &'static str> {
        let provider = SupportedProvider::from_id(&target.provider_id)
            .map_err(|_| "capability_unavailable")?;
        let one_shot_settings = af_desk_db::read_settings_json(&self.data_dir);
        if !crate::providers::display_text_supported(provider, &one_shot_settings) {
            return Err("capability_unavailable");
        }
        let shadow_host_mode = self.state.current_host_mode();
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(&self.db, &self.bot_id);
        let one_shot_autonomy = crate::policy_shadow::autonomy_input_for_kind(
            crate::policy_shadow::ExecutionAutonomyKind::BotOneShot,
            &one_shot_settings,
            af_protocol::policy::ElevationGrant::Absent,
            false,
        );
        let policy_resolved = crate::policy_shadow::enforce_provider_policy(
            crate::policy_shadow::ProviderPolicyParams {
                db: &self.db,
                data_dir: &self.data_dir,
                host_mode: shadow_host_mode,
                scope_paused: bot_paused,
                project_paused: false,
                requested_provider: provider.id(),
                requested_model: None,
                requested_account: self.account_id.as_deref(),
                account_ready: true,
                backup_accounts: Vec::new(),
                write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                autonomy: one_shot_autonomy,
            },
        )
        .map_err(|reason| reason.as_str())?;
        let resolved_model =
            crate::policy_shadow::resolved_model_for_cli(&policy_resolved.resolved_model);
        let _provider_turn_guard = self
            .state
            .env
            .provider_update
            .try_acquire_turn_guard(provider)
            .map_err(|_| crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE)?;

        let cwd = ensure_bot_workspace_dir(&self.data_dir, &self.bot_id)
            .map_err(|_| "model_unreachable")?;
        let cli = ProviderCli::resolve(&self.state.env, provider, &self.data_dir, &cwd)
            .map_err(|_| "capability_unavailable")?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "model_unreachable")?;

        let db = Arc::clone(&self.db);
        let data_dir = self.data_dir.clone();
        let pid = provider.id().to_string();
        let account_id = self.account_id.clone();
        let heartbeat_interval = self.state.progress_heartbeat_interval();

        rt.block_on(async move {
            let env_res = resolve_account_runtime_env(
                &db,
                &data_dir,
                &pid,
                account_id.as_deref(),
                None,
                true,
            )
            .await
            .map_err(|_| "capability_unavailable")?;
            let acc_env = AccountRuntimeEnv {
                env: env_res.env,
                env_remove: env_res.env_remove,
            };
            let instructions = TurnInstructions::with_bot_identity(
                request.instructions_md.clone(),
                EffectiveInstructions::empty_for_compat(),
            );
            let permission = ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                true,
            );
            let mut estop_rx = self.state.subscribe_estop_sweep();
            let shadow_bot_id = self.bot_id.clone();
            let shadow_db = Arc::clone(&db);
            let shadow_data_dir = data_dir.clone();
            let shadow_pid = pid.clone();
            let shadow_acc = account_id.clone();
            let shadow_model = resolved_model.clone();
            crate::policy_shadow::spawn_shadow_task("bot_text_only_one_shot", move || {
                let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                    crate::policy_shadow::ProviderShadowParams {
                        db: &shadow_db,
                        data_dir: &shadow_data_dir,
                        host_mode: shadow_host_mode,
                        site: "bot_text_only_one_shot",
                        session_id: None,
                        ctx: crate::policy_shadow::ShadowContext {
                            bot_id: Some(shadow_bot_id),
                            project_id: None,
                            reference_id: None,
                        },
                        scope_paused: false,
                        project_paused: false,
                        requested_provider: &shadow_pid,
                        requested_model: None,
                        requested_account: shadow_acc.as_deref(),
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_target: None,
                        requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                        shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                        parent_cap: af_protocol::policy::AutonomyLevel::Full,
                        grant: af_protocol::policy::ElevationGrant::Owner,
                        attended: false,
                        is_blackbox: false,
                        actual: crate::policy_shadow::ActualExecution {
                            will_start: true,
                            deny_reason: None,
                            provider: Some(shadow_pid.clone()),
                            model: shadow_model.clone(),
                            account: shadow_acc.clone(),
                            autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                            ask: Some(af_protocol::policy::ApprovalAskPolicy::Reject),
                        },
                    },
                );
            });
            let mut transport = provider
                .try_launch_in(
                    Some(&self.data_dir),
                    &TurnRequest {
                        prompt: &request.user_prompt,
                        resume_token: None,
                        model: resolved_model.as_deref(),
                        effort: one_shot_text_effort(provider),
                        service_tier: None,
                        instructions: &instructions,
                        handoff_context: None,
                        permission,
                        isolation: IsolationScope::Bot,
                        account_env: &acc_env,
                        routing: None,
                        readonly_mcp: None,
                        session_work_items_mcp: None,
                        lsp_bridge_mcp: None,
                        inline_report_mcp: None,
                        fallback_todo_mcp: None,
                        secret_request_mcp: None,
                        skill_mcp: None,
                        external_mcp: None,
                        attachments: &[],
                        extra_readable_dirs: &[],
                        cwd: Some(&cli.cwd),
                    },
                )
                .map_err(|_| "capability_unavailable")?;

            let (acp_cancel_tx, acp_cancel_rx) = tokio::sync::oneshot::channel::<()>();
            let scoped_launch = launch_gate.map(|launch| {
                move |command| -> crate::providers::drivers::LaunchGateFuture<'_> {
                    Box::pin(async move { launch(command).await })
                }
            });
            let disabled_providers =
                af_desk_db::settings::disabled_providers_from_settings(&one_shot_settings);
            let mut handles = TurnHandles {
                provider_label: &pid,
                disabled_providers: &disabled_providers,
                heartbeat_interval,
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: scoped_launch
                    .as_ref()
                    .map(|gate| gate as &crate::providers::drivers::LaunchGate<'_>),
                cancel_rx: Some(acp_cancel_rx),
            };
            let watch = OneShotTextWatch::attach(provider, &mut transport, &mut handles);
            let evidence = watch.evidence();
            let mut turn_fut = std::pin::pin!(watch.run(run_turn_with_evidence(
                &cli,
                &transport,
                handles,
                evidence,
                |_| {},
            )));
            let out = tokio::select! {
                biased;
                _ = async {
                    if let Some(cancel)=cancel {
                        let _=cancel.await;
                    }else{
                        std::future::pending::<()>().await;
                    }
                } => {
                    let _ = acp_cancel_tx.send(());
                    let _ = tokio::time::timeout(Duration::from_millis(600), &mut turn_fut).await;
                    return Err("draft_cancelled");
                }
                _ = estop_rx.changed() => {
                    let _ = acp_cancel_tx.send(());
                    let _ = tokio::time::timeout(Duration::from_millis(600), &mut turn_fut).await;
                    return Err("estop_active");
                }
                res = tokio::time::timeout(ONE_SHOT_TIMEOUT, &mut turn_fut) => {
                    res.map_err(|_| "model_unreachable")?
                        .map_err(|_| "model_unreachable")?
                }
            };

            let prose = out.parsed.text;
            let tool_call = parse_proposed_tool_call_from_text(&prose);
            Ok(ModelOneShotResponse { prose, tool_call })
        })
    }
}

pub struct PinnedSkillTurnInput<'a> {
    pub bot_id: &'a str,
    pub body: &'a Value,
    pub content_text: &'a str,
    pub is_runs_route: bool,
    pub has_explicit_model_selection: bool,
    pub model_selection: Option<af_desk_db::write_sessions::ChatTurnModel>,
    pub effort_override: Option<String>,
    pub attachment_context: Option<String>,
    pub uploads: &'a mut PendingUploads,
}

pub async fn handle_pinned_release_skill_turn(
    input: PinnedSkillTurnInput<'_>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let selected_skill = match parse_turn_skill_selection(input.body, input.content_text) {
        Ok(Some(sel)) => sel,
        Ok(None) => return None,
        Err((status, code, msg)) => return Some(ctx.err(status, code, &msg)),
    };

    let bots_root = ctx.db.data_dir().unwrap_or(ctx.data_dir).join("bots");
    let bid = input.bot_id.to_string();
    let skill_name = selected_skill.clone();
    let resolved = match run_db(ctx.db, move |db| {
        db.resolve_pinned_bot_skill_for_turn(&bid, &bots_root, &skill_name)
    })
    .await
    {
        Ok(r) => r,
        Err(err) => return Some(db_error_response(err, &b1)),
    };

    if let Some(binding) = resolved.release_binding {
        let requested_improvement_phase = input
            .body
            .get("improvementPhase")
            .and_then(Value::as_str)
            .and_then(crate::providers::improvement_scope::ImprovementPhase::parse);
        let is_gardener_skill =
            crate::providers::improvement_scope::is_codebase_gardener_skill_id(&binding.skill_id);
        let bid_gate = input.bot_id.to_string();
        let body_project_id = input
            .body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let skill_label_for_gate = format!("{}@{}", binding.skill_id, binding.version);
        let gardener_gate = match run_db(ctx.db, move |db| {
            resolve_pinned_gardener_plan(
                db,
                &bid_gate,
                body_project_id.as_deref(),
                &skill_label_for_gate,
            )
        })
        .await
        {
            Ok(Some(plan)) => {
                match gate_gardener_release_turn(
                    &plan,
                    plan.is_legacy_v1_pin,
                    requested_improvement_phase,
                ) {
                    Ok(decision) => Some((plan, decision)),
                    Err((status, code, msg)) => return Some(ctx.err(status, code, msg)),
                }
            }
            Ok(None) => None,
            Err(err) => return Some(db_error_response(err, &b1)),
        };

        if is_non_chat_mode(input.is_runs_route, input.body, input.content_text) {
            return Some(ctx.err(
                StatusCode::CONFLICT,
                "skill_requires_chat_mode",
                "This skill release can execute only in chat mode",
            ));
        }

        if binding.skill_id == "qa-summary" {
            if !input.is_runs_route && input.has_explicit_model_selection {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "skill_model_fixed",
                    "This skill controls its own model",
                ));
            }
            let db = Arc::clone(ctx.db);
            let state = Arc::clone(ctx.state);
            let data_dir = ctx.data_dir.to_path_buf();
            let bots_root = db.data_dir().unwrap_or(ctx.data_dir).join("bots");
            let bid_turn = input.bot_id.to_string();
            let content_owned = input.content_text.to_string();
            let body_owned = input.body.clone();
            let account_id = input
                .model_selection
                .as_ref()
                .and_then(|m| m.account_id.clone());
            let uploads = std::mem::take(input.uploads);
            let turn_res = tokio::task::spawn_blocking(move || {
                let executor = HostTextOnlyModelExecutor {
                    db: Arc::clone(&db),
                    state,
                    data_dir,
                    bot_id: bid_turn.clone(),
                    account_id,
                };
                execute_qa_summary_turn(QaSummaryTurnParams {
                    db: &db,
                    bots_root: &bots_root,
                    bot_id: &bid_turn,
                    body: &body_owned,
                    content: &content_owned,
                    binding: &binding,
                    executor: &executor,
                    override_targets: None,
                    uploads,
                })
            })
            .await;
            return Some(match turn_res {
                Ok(Ok(v)) => {
                    let is_dup = v.get("duplicate").and_then(Value::as_bool) == Some(true);
                    let status = if is_dup {
                        StatusCode::OK
                    } else {
                        StatusCode::CREATED
                    };
                    json_response_opts(status, &v, ctx.csp_host, ctx.skip_csp)
                }
                Ok(Err(err)) => db_error_response(err, &b1),
                Err(err) => ctx.err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    &err.to_string(),
                ),
            });
        }

        if input.is_runs_route {
            return None;
        }
        let skill_label = format!("{}@{}", binding.skill_id, binding.version);
        let (skill_instructions, improvement_meta) = match gardener_gate {
            Some((plan, decision)) => {
                let instructions = if is_gardener_skill && decision.replace_instructions {
                    String::new()
                } else {
                    binding.instructions_md.clone()
                };
                (
                    instructions,
                    Some((
                        plan.scope.as_str().to_string(),
                        decision.phase,
                        plan.skip_reason.map(str::to_string),
                    )),
                )
            }
            None => (binding.instructions_md.clone(), None),
        };
        let improvement_phase = improvement_meta.as_ref().map(|(_, phase, _)| *phase);
        let bid_turn = input.bot_id.to_string();
        let body_owned = input.body.clone();
        let uploads = std::mem::take(input.uploads);
        let model_selection = input.model_selection;
        let effort_override = input.effort_override;
        let attachment_context = input.attachment_context;
        let actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
        let requester_scope = crate::routes_batch3::request_read_scope(ctx);
        let res = run_db(ctx.db, move |db| {
            let (mut payload, mut turn) =
                prepare_direct_chat_turn(db, &bid_turn, &body_owned, uploads, actor_grant)?;
            apply_direct_turn_options(
                turn.as_mut(),
                model_selection,
                effort_override,
                attachment_context,
                Some((skill_label.clone(), skill_instructions)),
            );
            if let Some(t) = turn.as_mut() {
                t.set_improvement_phase(improvement_phase);
                t.set_requester_project_scope(requester_scope);
            }
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("release".to_string(), Value::String(skill_label));
                if let Some((scope, phase, skip_reason)) = improvement_meta {
                    obj.insert("improvementScope".to_string(), Value::String(scope));
                    obj.insert(
                        "improvementPhase".to_string(),
                        Value::String(phase.as_str().to_string()),
                    );
                    if let Some(reason) = skip_reason {
                        obj.insert("reasonCode".to_string(), Value::String(reason));
                    }
                }
            }
            Ok((payload, turn))
        })
        .await;
        return Some(match res {
            Ok((payload, Some(turn))) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                spawn_bot_chat_turn(
                    BotChatRuntime {
                        db: ctx.db.clone(),
                        state: ctx.state.bot.clone(),
                        realtime: ctx.realtime.clone(),
                        data_dir: ctx.data_dir.to_path_buf(),
                    },
                    turn,
                );
                json_response_opts(StatusCode::CREATED, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Ok((payload, None)) => {
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => super::bots_platform::direct_chat_error(err, ctx),
        });
    }

    None
}

struct GardenerGateDecision {
    phase: crate::providers::improvement_scope::ImprovementPhase,
    replace_instructions: bool,
}

fn resolve_pinned_gardener_plan(
    db: &af_desk_db::DeskDb,
    bot_id: &str,
    body_project_id: Option<&str>,
    skill_label: &str,
) -> Result<Option<crate::providers::improvement_scope::ImprovementPlan>, af_desk_db::DbError> {
    let bot = db.get_bot(bot_id)?;
    let project_id = body_project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            bot.get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    crate::providers::improvement_scope::resolve_bot_improvement_plan(
        db,
        &bot,
        project_id,
        &[skill_label.to_string()],
        None,
        crate::bot_chat_runner::tool_profile_for_bot(&bot),
    )
}

fn gate_gardener_release_turn(
    plan: &crate::providers::improvement_scope::ImprovementPlan,
    is_legacy_v1: bool,
    requested_phase: Option<crate::providers::improvement_scope::ImprovementPhase>,
) -> Result<GardenerGateDecision, (StatusCode, &'static str, &'static str)> {
    use crate::providers::improvement_scope::{
        GENERAL_GUIDANCE_UNAVAILABLE_CODE, ImprovementPhase, ImprovementScope,
    };
    if let Some(err) = plan.blocked_error(is_legacy_v1, requested_phase) {
        return Err(err);
    }
    match plan.scope {
        ImprovementScope::Projectless => {
            unreachable!("blocked_error rejects projectless plans")
        }
        ImprovementScope::General => {
            let doc_phase = plan.active_phase(Some(ImprovementPhase::Doc));
            plan.render_phase_guidance(doc_phase).map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    GENERAL_GUIDANCE_UNAVAILABLE_CODE,
                    "Mandatory references/general.md could not be loaded.",
                )
            })?;
            Ok(GardenerGateDecision {
                phase: ImprovementPhase::Doc,
                replace_instructions: true,
            })
        }
        ImprovementScope::Mixed => {
            let active = plan.active_phase(requested_phase);
            let replace_instructions = active.phase == ImprovementPhase::Doc;
            plan.render_phase_guidance(active).map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    GENERAL_GUIDANCE_UNAVAILABLE_CODE,
                    "Mandatory references/general.md could not be loaded.",
                )
            })?;
            Ok(GardenerGateDecision {
                phase: active.phase,
                replace_instructions,
            })
        }
        ImprovementScope::Coding => {
            let active = plan.active_phase(Some(ImprovementPhase::Code));
            Ok(GardenerGateDecision {
                phase: active.phase,
                replace_instructions: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::improvement_scope::{
        GENERAL_PROJECT_SKILL_BLOCKED_CODE, GIT_UNAVAILABLE_CODE, ImprovementPhase,
        ImprovementPlanInput, MIXED_SCOPE_UNENFORCEABLE_CODE, PROJECT_REQUIRED_CODE,
        resolve_improvement_plan,
    };
    use af_desk_db::models::{ProjectMode, ProjectRecord};

    fn test_project(
        id: &str,
        path: &std::path::Path,
        mode: ProjectMode,
        is_git_repo: bool,
        globs: Option<Vec<&str>>,
    ) -> ProjectRecord {
        ProjectRecord {
            id: id.to_string(),
            kind: "local".to_string(),
            name: id.to_string(),
            slug: id.to_string(),
            path: path.display().to_string(),
            is_git_repo,
            project_mode: mode,
            code_scope_globs: globs.map(|items| items.into_iter().map(str::to_string).collect()),
            default_branch: None,
            default_provider: None,
            default_model: None,
            default_effort: None,
            default_accounts: BTreeMap::new(),
            autonomy: None,
            autonomy_mode: "ask".to_string(),
            vision_path: String::new(),
            factory_limits: None,
            kill_switch: false,
            timezone: None,
            agent_ci_env: true,
            no_comment_policy: false,
            execution: af_desk_db::models::ProjectExecution {
                backend: "local".to_string(),
            },
            pinned: false,
            sort_order: 0,
            github: None,
            remote_warning: None,
            created_at: "2026-12-29T00:00:00Z".to_string(),
            updated_at: "2026-12-29T00:00:00Z".to_string(),
            archived_at: None,
        }
    }

    #[test]
    fn gardener_gate_blocks_legacy_v1_on_general_and_keeps_coding_compatible() {
        let dir = std::env::temp_dir().join(format!("af-genui-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).expect("src dir");

        let projectless = resolve_improvement_plan(ImprovementPlanInput {
            project: None,
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let err = gate_gardener_release_turn(&projectless, false, None)
            .err()
            .expect("projectless rejected");
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert_eq!(err.1, PROJECT_REQUIRED_CODE);

        let general = test_project("p-gen", &dir, ProjectMode::General, true, None);
        let gen_v1 = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&general),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        let err = gate_gardener_release_turn(&gen_v1, true, None)
            .err()
            .expect("legacy v1 blocked on general");
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert_eq!(err.1, GENERAL_PROJECT_SKILL_BLOCKED_CODE);

        let gen_v2 = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&general),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let err = gate_gardener_release_turn(&gen_v2, false, Some(ImprovementPhase::Code))
            .err()
            .expect("code phase blocked on general");
        assert_eq!(err.1, GENERAL_PROJECT_SKILL_BLOCKED_CODE);
        let ok = gate_gardener_release_turn(&gen_v2, false, None).expect("doc phase allowed");
        assert_eq!(ok.phase, ImprovementPhase::Doc);
        assert!(ok.replace_instructions);
        let gen_guidance = gen_v2
            .render_phase_guidance(gen_v2.active_phase(Some(ok.phase)))
            .expect("general guidance");
        assert!(gen_guidance.contains("rel=\"references/general.md\""));

        let mixed_empty = test_project("p-mix-empty", &dir, ProjectMode::Mixed, true, None);
        let mix_empty_plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&mixed_empty),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let err = gate_gardener_release_turn(&mix_empty_plan, false, Some(ImprovementPhase::Code))
            .err()
            .expect("mixed without globs blocks code phase");
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        assert_eq!(err.1, MIXED_SCOPE_UNENFORCEABLE_CODE);
        let doc_ok =
            gate_gardener_release_turn(&mix_empty_plan, false, None).expect("doc phase safe");
        assert_eq!(doc_ok.phase, ImprovementPhase::Doc);
        assert!(doc_ok.replace_instructions);

        let mixed_ok = test_project(
            "p-mix",
            &dir,
            ProjectMode::Mixed,
            true,
            Some(vec!["src/**"]),
        );
        let mix_plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&mixed_ok),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let mix_code_ok =
            gate_gardener_release_turn(&mix_plan, false, Some(ImprovementPhase::Code))
                .expect("mixed code phase allowed when globs valid");
        assert_eq!(mix_code_ok.phase, ImprovementPhase::Code);
        assert!(!mix_code_ok.replace_instructions);
        let mix_doc = gate_gardener_release_turn(&mix_plan, false, None)
            .expect("mixed doc phase stays allowed");
        assert_eq!(mix_doc.phase, ImprovementPhase::Doc);
        assert!(mix_doc.replace_instructions);

        let mix_v1_plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&mixed_ok),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        let mix_v1_err =
            gate_gardener_release_turn(&mix_v1_plan, true, Some(ImprovementPhase::Code))
                .err()
                .expect("mixed legacy v1 must fail closed");
        assert_eq!(mix_v1_err.0, StatusCode::FORBIDDEN);
        assert_eq!(mix_v1_err.1, MIXED_SCOPE_UNENFORCEABLE_CODE);

        let coding = test_project("p-code", &dir, ProjectMode::Coding, true, None);
        let coding_v1 = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        let ok =
            gate_gardener_release_turn(&coding_v1, true, None).expect("v1 coding stays allowed");
        assert_eq!(ok.phase, ImprovementPhase::Code);
        assert!(!ok.replace_instructions);

        let coding_no_git = test_project("p-code-ng", &dir, ProjectMode::Coding, false, None);
        let coding_ng_plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding_no_git),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let doc_ok = gate_gardener_release_turn(&coding_ng_plan, false, None)
            .expect("coding without git allows doc phase");
        assert_eq!(doc_ok.phase, ImprovementPhase::Doc);
        let err = gate_gardener_release_turn(&coding_ng_plan, false, Some(ImprovementPhase::Code))
            .err()
            .expect("coding without git blocks code phase");
        assert_eq!(err.1, GIT_UNAVAILABLE_CODE);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gardener_gate_enforces_scope_for_non_gardener_pinned_skill_on_strict_gardener_bot() {
        let dir = std::env::temp_dir().join(format!("af-genui-non-cg-{}", uuid::Uuid::new_v4()));
        let mixed_dir = dir.join("mixed");
        let coding_no_git_dir = dir.join("coding-no-git");
        std::fs::create_dir_all(mixed_dir.join("src")).expect("mixed src");
        std::fs::create_dir_all(mixed_dir.join(".git")).expect("mixed git");
        std::fs::create_dir_all(&coding_no_git_dir).expect("coding no git");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = af_desk_db::DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db");
        db.create_project(&json!({
            "id": "p-mixed",
            "name": "Mixed",
            "path": mixed_dir.display().to_string(),
            "kind": "local",
            "isGitRepo": true,
            "projectMode": "mixed",
            "codeScopeGlobs": ["src/**"]
        }))
        .expect("mixed project");
        db.create_project(&json!({
            "id": "p-code-nogit",
            "name": "Coding No Git",
            "path": coding_no_git_dir.display().to_string(),
            "kind": "local",
            "isGitRepo": false,
            "projectMode": "coding"
        }))
        .expect("coding no git project");
        db.create_bot(&json!({
            "botId": "bot-strict-cg",
            "slug": "codebase-gardener",
            "displayName": "Gardener",
            "role": "점검",
            "originTemplateId": "codebase-gardener",
            "writeMode": "read_only"
        }))
        .expect("strict gardener bot");
        db.create_bot(&json!({
            "botId": "bot-plain",
            "slug": "writer",
            "displayName": "Writer",
            "role": "작성",
            "writeMode": "read_only"
        }))
        .expect("plain bot");

        let projless =
            resolve_pinned_gardener_plan(&db, "bot-strict-cg", None, "other-skill@1.0.0")
                .expect("resolve projectless")
                .expect("strict gardener must remain gated");
        let err = gate_gardener_release_turn(&projless, projless.is_legacy_v1_pin, None)
            .err()
            .expect("projectless must block");
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert_eq!(err.1, PROJECT_REQUIRED_CODE);

        let mixed = resolve_pinned_gardener_plan(
            &db,
            "bot-strict-cg",
            Some("p-mixed"),
            "other-skill@1.0.0",
        )
        .expect("resolve mixed")
        .expect("strict gardener must remain gated");
        let mixed_code_ok = gate_gardener_release_turn(
            &mixed,
            mixed.is_legacy_v1_pin,
            Some(ImprovementPhase::Code),
        )
        .expect("mixed code allowed for non-legacy strict gardener with valid globs");
        assert_eq!(mixed_code_ok.phase, ImprovementPhase::Code);
        assert!(!mixed_code_ok.replace_instructions);
        let mixed_doc = gate_gardener_release_turn(&mixed, mixed.is_legacy_v1_pin, None)
            .expect("mixed doc allowed");
        assert_eq!(mixed_doc.phase, ImprovementPhase::Doc);

        let coding_ng = resolve_pinned_gardener_plan(
            &db,
            "bot-strict-cg",
            Some("p-code-nogit"),
            "other-skill@1.0.0",
        )
        .expect("resolve coding no git")
        .expect("strict gardener must remain gated");
        let ng_doc = gate_gardener_release_turn(&coding_ng, coding_ng.is_legacy_v1_pin, None)
            .expect("coding without git allows doc phase");
        assert_eq!(ng_doc.phase, ImprovementPhase::Doc);
        let ng_err = gate_gardener_release_turn(
            &coding_ng,
            coding_ng.is_legacy_v1_pin,
            Some(ImprovementPhase::Code),
        )
        .err()
        .expect("coding without git must block code phase");
        assert_eq!(ng_err.0, StatusCode::CONFLICT);
        assert_eq!(ng_err.1, GIT_UNAVAILABLE_CODE);

        let plain = resolve_pinned_gardener_plan(&db, "bot-plain", None, "other-skill@1.0.0")
            .expect("resolve plain");
        assert!(plain.is_none());

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
