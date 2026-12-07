use std::collections::BTreeMap;

use af_desk_db::write::new_uuid;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, prepare_bot_chat_turn, spawn_bot_chat_turn,
};
use crate::event_hub::sync_db_events_and_notify;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

fn extract_genui_submit_values(
    body: &Value,
) -> Result<Value, (StatusCode, &'static str, &'static str)> {
    if let Some(action) = body.get("action") {
        let name = action
            .get("name")
            .or_else(|| action.get("event").and_then(|ev| ev.get("name")))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "approve" | "deny" | "reject" | "bypass" | "execute_approval"
        ) {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_genui_submit",
                "Action name must not mimic an approval decision",
            ));
        }
    }
    body.get("values")
        .filter(|v| v.is_object())
        .or_else(|| {
            body.get("action")
                .and_then(|a| {
                    a.get("context")
                        .or_else(|| a.get("event").and_then(|e| e.get("context")))
                })
                .filter(|v| v.is_object())
        })
        .cloned()
        .ok_or((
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
            let res = run_db(ctx.db, move |db| db.list_bot_genui_blocks(&bid)).await;
            return Some(match res {
                Ok(items) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "blocks": items }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let block_id = body
                .get("blockId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            if let Some(obj) = body.as_object_mut() {
                obj.insert("blockId".to_string(), Value::String(block_id));
                obj.insert("botId".to_string(), Value::String(bot_id.clone()));
                obj.entry("status".to_string())
                    .or_insert_with(|| Value::String("open".to_string()));
            }
            crate::decision_evidence::normalize_genui_block_agent_input(
                &mut body,
                &crate::agy_routing::redact_clean_text,
            );
            let bid = bot_id.clone();
            let block_for_db = body;
            let res = run_db(ctx.db, move |db| {
                db.create_bot_genui_block(&bid, &block_for_db)
            })
            .await;
            return Some(match res {
                Ok(stored) => {
                    json_response_opts(StatusCode::CREATED, &stored, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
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
            crate::triangulation::handle_bot_genui_triangulate(&bot_id, block_id, ctx).await,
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
        let res = run_db(ctx.db, move |db| {
            db.submit_bot_genui_block(&bid, &blk_id, &values, &actor)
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
    let mut ordered = BTreeMap::new();
    if let Some(obj) = values.as_object() {
        for (k, v) in obj {
            let formatted = match v {
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                Value::Null => "null".to_string(),
                other => other.to_string(),
            };
            ordered.insert(k.clone(), formatted);
        }
    }
    let lines: Vec<String> = ordered
        .into_iter()
        .map(|(k, v)| format!("- {k}: {v}"))
        .collect();
    let header = match title.trim() {
        "" => format!("[Owner form submission ({block_id})]"),
        t => format!("[Owner form submission \"{t}\" ({block_id})]"),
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
) -> Result<(), Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if decision == "deny" {
        let bid = bot_id.to_string();
        let aid = approval_id.to_string();
        if let Err(err) = run_db(ctx.db, move |db| {
            db.mark_genui_submission_cancelled_for_approval(&bid, &aid)
        })
        .await
        {
            return Err(db_error_response(err, &b1));
        }
        return Ok(());
    }

    if decision != "approve" {
        return Ok(());
    }

    let bid = bot_id.to_string();
    let aid = approval_id.to_string();
    let delivery_opt = match run_db(ctx.db, move |db| {
        db.consume_genui_submission_for_approval(&bid, &aid)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return Err(db_error_response(err, &b1)),
    };

    let Some(delivery) = delivery_opt else {
        return Ok(());
    };

    let prompt =
        format_genui_submission_prompt(&delivery.title, &delivery.block_id, &delivery.values);
    let conv_id = delivery
        .conversation_id
        .clone()
        .unwrap_or_else(|| format!("conv-{}", delivery.bot_id));
    let body = json!({
        "conversationId": conv_id,
        "clientMessageId": format!("genui-submit:{}", delivery.approval_id),
        "content": prompt,
    });
    let delivery_bot_id = delivery.bot_id.clone();
    let turn_res = run_db(ctx.db, move |db| {
        prepare_bot_chat_turn(db, &delivery_bot_id, &body, BotChatOrigin::Direct)
    })
    .await;

    match turn_res {
        Ok((_payload, Some(turn))) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            spawn_bot_chat_turn(
                BotChatRuntime {
                    db: ctx.db.clone(),
                    state: ctx.state.clone(),
                    realtime: ctx.realtime.clone(),
                    data_dir: ctx.data_dir.to_path_buf(),
                },
                turn,
            );
        }
        Ok((_payload, None)) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        Err(err) => return Err(db_error_response(err, &b1)),
    }

    if let Some(obj) = result_payload.as_object_mut() {
        obj.insert("genuiDelivered".to_string(), Value::Bool(true));
        obj.insert("genuiRunId".to_string(), Value::String(delivery.run_id));
        obj.insert("genuiBlockId".to_string(), Value::String(delivery.block_id));
    }
    Ok(())
}
