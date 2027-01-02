use af_desk_db::DirectApiTokenUsage;
use serde_json::{Value, json};

use super::required_non_negative_i64;
use super::transport::{
    ANTHROPIC_API_VERSION, ANTHROPIC_VERSION_HEADER, DirectApiHttpResponse,
    ValidatedDirectApiTarget, validate_target,
};
use super::types::{
    DirectApiError, DirectApiMessage, DirectApiRequest, DirectApiResponse, DirectApiRuntime,
    DirectApiStopReason, DirectApiToolCall,
};

pub(crate) fn build_target(
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    let url = format!(
        "https://{}/v1/messages",
        DirectApiRuntime::AnthropicMessages.fixed_host()
    );
    validate_target(DirectApiRuntime::AnthropicMessages, &url, allowed_hosts)
}

pub(crate) fn extra_headers() -> Vec<(&'static str, &'static str)> {
    vec![(ANTHROPIC_VERSION_HEADER, ANTHROPIC_API_VERSION)]
}

const ANTHROPIC_PROPERTY_KEY_MAX_LEN: usize = 64;

fn is_valid_anthropic_property_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= ANTHROPIC_PROPERTY_KEY_MAX_LEN
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

fn redact_for_log(raw: &str) -> String {
    af_redact::redact_sensitive_text(raw)
        .chars()
        .take(64)
        .collect()
}

fn invalid_top_level_property_key(input_schema: &Value) -> Option<&str> {
    let props = input_schema.get("properties")?.as_object()?;
    props
        .keys()
        .find(|key| !is_valid_anthropic_property_key(key))
        .map(String::as_str)
}

pub(crate) fn encode_request(request: &DirectApiRequest) -> Result<Vec<u8>, DirectApiError> {
    let model = request.model.trim();
    if model.is_empty() || model.eq_ignore_ascii_case("default") {
        return Err(DirectApiError::invalid_model(
            "Anthropic Messages requires an explicit model",
        ));
    }
    if request.max_output_tokens == 0 {
        return Err(DirectApiError::invalid_request(
            "max_output_tokens must be positive",
        ));
    }
    let mut messages = Vec::with_capacity(request.messages.len());
    for message in &request.messages {
        match message {
            DirectApiMessage::UserText(text) => {
                messages.push(json!({"role": "user", "content": text}));
            }
            DirectApiMessage::Assistant {
                text,
                tool_calls,
                provider_payload,
            } => {
                if let Some(Value::Array(raw_blocks)) = provider_payload {
                    messages.push(json!({"role": "assistant", "content": raw_blocks}));
                } else {
                    let mut blocks = Vec::new();
                    if !text.is_empty() {
                        blocks.push(json!({"type": "text", "text": text}));
                    }
                    for tc in tool_calls {
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": tc.id,
                            "name": tc.name,
                            "input": tc.arguments,
                        }));
                    }
                    messages.push(json!({"role": "assistant", "content": blocks}));
                }
            }
            DirectApiMessage::ToolResults(results) => {
                let blocks: Vec<Value> = results
                    .iter()
                    .map(|res| {
                        json!({
                            "type": "tool_result",
                            "tool_use_id": res.call_id,
                            "content": res.content,
                        })
                    })
                    .collect();
                messages.push(json!({"role": "user", "content": blocks}));
            }
        }
    }
    let mut body = json!({
        "model": model,
        "max_tokens": request.max_output_tokens,
        "stream": false,
        "service_tier": "standard_only",
        "messages": messages,
    });
    if let Some(system) = request.system.as_deref().filter(|s| !s.is_empty()) {
        body["system"] = Value::String(system.to_string());
    }
    if !request.tools.is_empty() {
        let mut tools = Vec::with_capacity(request.tools.len());
        for tool in &request.tools {
            if let Some(bad_key) = invalid_top_level_property_key(&tool.input_schema) {
                let logged_tool = redact_for_log(&tool.name);
                let logged_key = redact_for_log(bad_key);
                eprintln!(
                    "direct_api: dropped Anthropic tool {logged_tool:?} (invalid top-level input property key {logged_key:?})"
                );
                continue;
            }
            tools.push(json!({
                "name": tool.name,
                "description": tool.description,
                "input_schema": tool.input_schema,
            }));
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }
    }
    serde_json::to_vec(&body)
        .map_err(|_| DirectApiError::invalid_request("Failed to serialize Anthropic request"))
}

fn optional_non_negative_i64(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<i64, DirectApiError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(val) => {
            let parsed = val.as_i64().ok_or_else(|| {
                DirectApiError::invalid_response(format!("Invalid usage field '{key}'"))
            })?;
            if parsed < 0 {
                return Err(DirectApiError::invalid_response(format!(
                    "Usage field '{key}' must be non-negative"
                )));
            }
            Ok(parsed)
        }
    }
}

pub(crate) fn parse_response(
    response: &DirectApiHttpResponse,
) -> Result<DirectApiResponse, DirectApiError> {
    if response.status != 200 {
        return Err(DirectApiError::provider_http_status(response.status));
    }
    let root: Value = serde_json::from_slice(&response.body)
        .map_err(|_| DirectApiError::invalid_response("Invalid JSON in Anthropic response"))?;
    let usage_obj = root
        .get("usage")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            DirectApiError::invalid_response("Missing usage object in Anthropic response")
        })?;
    if let Some(tier) = usage_obj.get("service_tier").filter(|v| !v.is_null())
        && tier.as_str() != Some("standard")
    {
        return Err(DirectApiError::invalid_response(
            "Unexpected Anthropic service_tier in response",
        ));
    }
    let usage = DirectApiTokenUsage {
        input_tokens: required_non_negative_i64(usage_obj, "input_tokens")?,
        cache_read_tokens: optional_non_negative_i64(usage_obj, "cache_read_input_tokens")?,
        cache_write_tokens: optional_non_negative_i64(usage_obj, "cache_creation_input_tokens")?,
        cache_write_tokens_by_ttl: None,
        output_tokens: required_non_negative_i64(usage_obj, "output_tokens")?,
        reasoning_tokens: 0,
    };
    let content = root
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            DirectApiError::invalid_response("Missing content array in Anthropic response")
        })?;
    let mut text_parts = Vec::new();
    let mut tool_calls = Vec::new();
    for block in content {
        let Some(kind) = block.get("type").and_then(Value::as_str) else {
            continue;
        };
        match kind {
            "text" => {
                if let Some(chunk) = block.get("text").and_then(Value::as_str) {
                    text_parts.push(chunk);
                }
            }
            "tool_use" => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| DirectApiError::invalid_response("tool_use missing id"))?;
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| DirectApiError::invalid_response("tool_use missing name"))?;
                let input = block
                    .get("input")
                    .cloned()
                    .ok_or_else(|| DirectApiError::invalid_response("tool_use missing input"))?;
                tool_calls.push(DirectApiToolCall {
                    id: id.to_string(),
                    wire_id: Some(id.to_string()),
                    name: name.to_string(),
                    arguments: input,
                });
            }
            _ => {}
        }
    }
    let raw_stop = root.get("stop_reason").and_then(Value::as_str);
    let stop_reason = match raw_stop {
        Some("end_turn") => DirectApiStopReason::EndTurn,
        Some("tool_use") => DirectApiStopReason::ToolUse,
        Some("max_tokens") => DirectApiStopReason::MaxTokens,
        Some("refusal") => DirectApiStopReason::Refusal,
        _ => DirectApiStopReason::Other,
    };
    Ok(DirectApiResponse {
        text: text_parts.join(""),
        tool_calls,
        stop_reason,
        stop_reason_detail: raw_stop.map(ToString::to_string),
        usage,
        provider_payload: Some(Value::Array(content.clone())),
    })
}
