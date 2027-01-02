use af_desk_db::DirectApiTokenUsage;
use af_desk_db::direct_api_ledger::CacheWriteByTtl;
use serde_json::{Value, json};

use super::required_non_negative_i64;
use super::transport::{DirectApiHttpResponse, ValidatedDirectApiTarget, validate_target};
use super::types::{
    DirectApiError, DirectApiMessage, DirectApiRequest, DirectApiResponse, DirectApiRuntime,
    DirectApiStopReason, DirectApiToolCall,
};

pub(crate) fn build_target(
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    let url = format!(
        "https://{}/v1/responses",
        DirectApiRuntime::OpenaiResponses.fixed_host()
    );
    validate_target(DirectApiRuntime::OpenaiResponses, &url, allowed_hosts)
}

fn is_reasoning_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("gpt-5")
}

fn has_reasoning_item(messages: &[DirectApiMessage]) -> bool {
    messages.iter().any(|msg| match msg {
        DirectApiMessage::Assistant {
            provider_payload: Some(Value::Array(items)),
            ..
        } => items
            .iter()
            .any(|item| item.get("type").and_then(Value::as_str) == Some("reasoning")),
        _ => false,
    })
}

pub(crate) fn encode_request(request: &DirectApiRequest) -> Result<Vec<u8>, DirectApiError> {
    let model = request.model.trim();
    if model.is_empty() || model.eq_ignore_ascii_case("default") {
        return Err(DirectApiError::invalid_model(
            "OpenAI Responses requires an explicit model",
        ));
    }
    if request.max_output_tokens == 0 {
        return Err(DirectApiError::invalid_request(
            "max_output_tokens must be positive",
        ));
    }
    let mut input_items = Vec::new();
    for message in &request.messages {
        match message {
            DirectApiMessage::UserText(text) => {
                input_items.push(json!({"role": "user", "content": text}));
            }
            DirectApiMessage::Assistant {
                text,
                tool_calls,
                provider_payload,
            } => {
                if let Some(Value::Array(raw_items)) = provider_payload {
                    for item in raw_items {
                        if item.get("type").and_then(Value::as_str) == Some("reasoning")
                            && item.get("encrypted_content").is_none()
                        {
                            continue;
                        }
                        input_items.push(item.clone());
                    }
                } else {
                    if !text.is_empty() {
                        input_items.push(json!({
                            "type": "message",
                            "role": "assistant",
                            "content": [{"type": "output_text", "text": text}],
                        }));
                    }
                    for tc in tool_calls {
                        let args = serde_json::to_string(&tc.arguments).map_err(|_| {
                            DirectApiError::invalid_request("Failed to encode tool call arguments")
                        })?;
                        input_items.push(json!({
                            "type": "function_call",
                            "call_id": tc.id,
                            "name": tc.name,
                            "arguments": args,
                        }));
                    }
                }
            }
            DirectApiMessage::ToolResults(results) => {
                for res in results {
                    input_items.push(json!({
                        "type": "function_call_output",
                        "call_id": res.call_id,
                        "output": res.content,
                    }));
                }
            }
        }
    }
    let mut body = json!({
        "model": model,
        "store": false,
        "stream": false,
        "service_tier": "default",
        "max_output_tokens": request.max_output_tokens,
        "input": input_items,
    });
    if is_reasoning_model(model) || has_reasoning_item(&request.messages) {
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    if let Some(system) = request.system.as_deref().filter(|s| !s.is_empty()) {
        body["instructions"] = Value::String(system.to_string());
    }
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.input_schema,
                    "strict": false,
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
    }
    serde_json::to_vec(&body)
        .map_err(|_| DirectApiError::invalid_request("Failed to serialize OpenAI request"))
}

fn nested_usage_object<'a>(
    obj: &'a serde_json::Map<String, Value>,
    parent: &str,
) -> Result<Option<&'a serde_json::Map<String, Value>>, DirectApiError> {
    let Some(parent_val) = obj.get(parent) else {
        return Ok(None);
    };
    if parent_val.is_null() {
        return Ok(None);
    }
    parent_val
        .as_object()
        .map(Some)
        .ok_or_else(|| DirectApiError::invalid_response(format!("Invalid usage object '{parent}'")))
}

fn optional_non_negative_i64(
    obj: &serde_json::Map<String, Value>,
    parent_label: &str,
    child: &str,
) -> Result<Option<i64>, DirectApiError> {
    match obj.get(child) {
        None | Some(Value::Null) => Ok(None),
        Some(val) => {
            let parsed = val.as_i64().ok_or_else(|| {
                DirectApiError::invalid_response(format!(
                    "Invalid usage field '{parent_label}.{child}'"
                ))
            })?;
            if parsed < 0 {
                return Err(DirectApiError::invalid_response(format!(
                    "Usage field '{parent_label}.{child}' must be non-negative"
                )));
            }
            Ok(Some(parsed))
        }
    }
}

fn parse_input_tokens_details(
    usage_obj: &serde_json::Map<String, Value>,
) -> Result<(i64, i64, Option<CacheWriteByTtl>), DirectApiError> {
    let no_writes = CacheWriteByTtl {
        ttl_30m: 0,
        ttl_12h: 0,
    };
    let Some(details) = nested_usage_object(usage_obj, "input_tokens_details")? else {
        return Ok((0, 0, Some(no_writes)));
    };
    let cached =
        optional_non_negative_i64(details, "input_tokens_details", "cached_tokens")?.unwrap_or(0);
    let total = optional_non_negative_i64(details, "input_tokens_details", "cache_write_tokens")?;
    let Some(ttl) = nested_usage_object(details, "cache_write_tokens_details")? else {
        let writes = total.unwrap_or(0);
        return Ok((cached, writes, (writes == 0).then_some(no_writes)));
    };
    if ttl
        .keys()
        .any(|key| !matches!(key.as_str(), "ttl_30m_tokens" | "ttl_12h_tokens"))
    {
        return Err(DirectApiError::invalid_response(
            "unknown cache write retention",
        ));
    }
    let label = "input_tokens_details.cache_write_tokens_details";
    let short = optional_non_negative_i64(ttl, label, "ttl_30m_tokens")?;
    let long = optional_non_negative_i64(ttl, label, "ttl_12h_tokens")?;
    let sum = short
        .unwrap_or(0)
        .checked_add(long.unwrap_or(0))
        .ok_or_else(|| {
            DirectApiError::invalid_response("cache_write_tokens_details sum overflowed")
        })?;
    let breakdown = short
        .zip(long)
        .filter(|_| total.is_none_or(|n| n == sum))
        .map(|(ttl_30m, ttl_12h)| CacheWriteByTtl { ttl_30m, ttl_12h });
    Ok((cached, total.unwrap_or(0).max(sum), breakdown))
}

pub(crate) fn parse_response(
    response: &DirectApiHttpResponse,
) -> Result<DirectApiResponse, DirectApiError> {
    if response.status != 200 {
        return Err(DirectApiError::provider_http_status(response.status));
    }
    let root: Value = serde_json::from_slice(&response.body)
        .map_err(|_| DirectApiError::invalid_response("Invalid JSON in OpenAI response"))?;
    let status = root.get("status").and_then(Value::as_str);
    if status == Some("failed") || root.get("error").is_some_and(|v| !v.is_null()) {
        return Err(DirectApiError::new(
            "direct_api_provider_error",
            502,
            "OpenAI Responses returned failed status",
        ));
    }
    if let Some(tier) = root.get("service_tier").filter(|v| !v.is_null())
        && tier.as_str() != Some("default")
    {
        return Err(DirectApiError::invalid_response(
            "Unexpected OpenAI service_tier in response",
        ));
    }
    let is_incomplete = status == Some("incomplete");
    let incomplete_reason = root
        .get("incomplete_details")
        .and_then(|d| d.get("reason"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let usage_obj = root
        .get("usage")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            DirectApiError::invalid_response("Missing usage object in OpenAI response")
        })?;
    let raw_input = required_non_negative_i64(usage_obj, "input_tokens")?;
    let (cached, cache_write, cache_write_tokens_by_ttl) = parse_input_tokens_details(usage_obj)?;
    let cached_and_written = cached.checked_add(cache_write).ok_or_else(|| {
        DirectApiError::invalid_response("cached_tokens plus cache_write_tokens overflowed")
    })?;
    if cached_and_written > raw_input {
        return Err(DirectApiError::invalid_response(
            "cached_tokens plus cache_write_tokens exceeded input_tokens",
        ));
    }
    let raw_output = required_non_negative_i64(usage_obj, "output_tokens")?;
    let reasoning = nested_usage_object(usage_obj, "output_tokens_details")?
        .map(|details| {
            optional_non_negative_i64(details, "output_tokens_details", "reasoning_tokens")
        })
        .transpose()?
        .flatten()
        .unwrap_or(0);
    if reasoning > raw_output {
        return Err(DirectApiError::invalid_response(
            "reasoning_tokens exceeded output_tokens",
        ));
    }
    let usage = DirectApiTokenUsage {
        input_tokens: raw_input - cached_and_written,
        cache_read_tokens: cached,
        cache_write_tokens: cache_write,
        cache_write_tokens_by_ttl,
        output_tokens: raw_output - reasoning,
        reasoning_tokens: reasoning,
    };
    let output_items = root
        .get("output")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            DirectApiError::invalid_response("Missing output array in OpenAI response")
        })?;
    let mut text_parts = Vec::new();
    let mut refusal_parts = Vec::new();
    let mut tool_calls = Vec::new();
    for item in output_items {
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                if let Some(content) = item.get("content").and_then(Value::as_array) {
                    for part in content {
                        match part.get("type").and_then(Value::as_str) {
                            Some("output_text") => {
                                if let Some(text) = part.get("text").and_then(Value::as_str) {
                                    text_parts.push(text);
                                }
                            }
                            Some("refusal") => {
                                if let Some(text) = part.get("refusal").and_then(Value::as_str) {
                                    refusal_parts.push(text);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some("function_call") => {
                if is_incomplete {
                    continue;
                }
                let call_id = item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        DirectApiError::invalid_response("function_call missing call_id")
                    })?;
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        DirectApiError::invalid_response("function_call missing name")
                    })?;
                let raw_args = item
                    .get("arguments")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        DirectApiError::invalid_response("function_call missing arguments")
                    })?;
                let parsed_args: Value = serde_json::from_str(raw_args).map_err(|_| {
                    DirectApiError::invalid_response("function_call arguments are not valid JSON")
                })?;
                tool_calls.push(DirectApiToolCall {
                    id: call_id.to_string(),
                    wire_id: Some(call_id.to_string()),
                    name: name.to_string(),
                    arguments: parsed_args,
                });
            }
            _ => {}
        }
    }
    let has_refusal = !refusal_parts.is_empty();
    let stop_reason = match status {
        Some("incomplete") if incomplete_reason.as_deref() == Some("content_filter") => {
            DirectApiStopReason::Safety
        }
        Some("incomplete") => DirectApiStopReason::Incomplete,
        Some("completed") if has_refusal => DirectApiStopReason::Refusal,
        Some("completed") if !tool_calls.is_empty() => DirectApiStopReason::ToolUse,
        Some("completed") => DirectApiStopReason::EndTurn,
        _ if has_refusal => DirectApiStopReason::Refusal,
        _ => DirectApiStopReason::Other,
    };
    let refused_detail =
        (stop_reason == DirectApiStopReason::Refusal).then(|| "refusal".to_string());
    let text = if has_refusal && text_parts.is_empty() {
        refusal_parts.join("")
    } else {
        text_parts.join("")
    };
    Ok(DirectApiResponse {
        text,
        tool_calls,
        stop_reason,
        stop_reason_detail: refused_detail
            .or(incomplete_reason)
            .or_else(|| status.map(ToString::to_string)),
        usage,
        provider_payload: Some(Value::Array(output_items.clone())),
    })
}
