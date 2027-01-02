use af_desk_db::DirectApiTokenUsage;
use serde_json::{Value, json};

use super::required_non_negative_i64;
use super::transport::{
    DirectApiHttpResponse, ValidatedDirectApiTarget, validate_google_model_segment, validate_target,
};
use super::types::{
    DirectApiError, DirectApiMessage, DirectApiRequest, DirectApiResponse, DirectApiRuntime,
    DirectApiStopReason, DirectApiToolCall,
};

pub(crate) fn build_target(
    model: &str,
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    validate_google_model_segment(model)?;
    let trimmed = model.trim();
    let url = format!(
        "https://{}/v1beta/models/{trimmed}:generateContent",
        DirectApiRuntime::GoogleGenerateContent.fixed_host()
    );
    validate_target(DirectApiRuntime::GoogleGenerateContent, &url, allowed_hosts)
}

pub(crate) fn encode_request(request: &DirectApiRequest) -> Result<Vec<u8>, DirectApiError> {
    validate_google_model_segment(&request.model)?;
    if request.max_output_tokens == 0 {
        return Err(DirectApiError::invalid_request(
            "max_output_tokens must be positive",
        ));
    }
    let mut contents = Vec::with_capacity(request.messages.len());
    for message in &request.messages {
        match message {
            DirectApiMessage::UserText(text) => {
                contents.push(json!({
                    "role": "user",
                    "parts": [{"text": text}],
                }));
            }
            DirectApiMessage::Assistant {
                text,
                tool_calls,
                provider_payload,
            } => {
                if let Some(raw_content) = provider_payload {
                    contents.push(raw_content.clone());
                } else {
                    let mut parts = Vec::new();
                    if !text.is_empty() {
                        parts.push(json!({"text": text}));
                    }
                    for tc in tool_calls {
                        let mut fc = json!({
                            "name": tc.name,
                            "args": tc.arguments,
                        });
                        if let Some(wire_id) = tc.wire_id.as_deref().filter(|s| !s.is_empty()) {
                            fc["id"] = Value::String(wire_id.to_string());
                        }
                        parts.push(json!({"functionCall": fc}));
                    }
                    contents.push(json!({"role": "model", "parts": parts}));
                }
            }
            DirectApiMessage::ToolResults(results) => {
                let parts: Vec<Value> = results
                    .iter()
                    .map(|res| {
                        let mut fr = json!({
                            "name": res.name,
                            "response": {"result": res.content},
                        });
                        if let Some(wire_id) = res.wire_id.as_deref().filter(|s| !s.is_empty()) {
                            fr["id"] = Value::String(wire_id.to_string());
                        }
                        json!({"functionResponse": fr})
                    })
                    .collect();
                contents.push(json!({"role": "user", "parts": parts}));
            }
        }
    }
    let mut body = json!({
        "contents": contents,
        "generationConfig": {
            "maxOutputTokens": request.max_output_tokens,
            "candidateCount": 1,
        },
    });
    if let Some(system) = request.system.as_deref().filter(|s| !s.is_empty()) {
        body["systemInstruction"] = json!({"parts": [{"text": system}]});
    }
    if !request.tools.is_empty() {
        let decls: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parametersJsonSchema": tool.input_schema,
                })
            })
            .collect();
        body["tools"] = json!([{"functionDeclarations": decls}]);
    }
    serde_json::to_vec(&body)
        .map_err(|_| DirectApiError::invalid_request("Failed to serialize Google request"))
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

fn is_safety_finish_reason(reason: Option<&str>) -> bool {
    matches!(
        reason,
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII")
    )
}

fn is_contentless_finish_reason(
    reason: Option<&str>,
    has_explicit_candidates_tokens: bool,
) -> bool {
    is_safety_finish_reason(reason)
        || reason == Some("MAX_TOKENS")
        || (has_explicit_candidates_tokens
            && matches!(
                reason,
                Some("MALFORMED_FUNCTION_CALL" | "OTHER" | "LANGUAGE" | "STOP")
            ))
}

fn has_reconciled_total_tokens(
    usage_obj: &serde_json::Map<String, Value>,
    raw_prompt: i64,
    tool_use_prompt_tokens: i64,
    thoughts_tokens: i64,
) -> bool {
    let Some(total) = usage_obj.get("totalTokenCount").and_then(Value::as_i64) else {
        return false;
    };
    if total < 0 {
        return false;
    }
    raw_prompt
        .checked_add(tool_use_prompt_tokens)
        .and_then(|v| v.checked_add(thoughts_tokens))
        .is_some_and(|accounted| accounted == total)
}

fn has_explicit_candidates_tokens(usage_obj: &serde_json::Map<String, Value>) -> bool {
    usage_obj
        .get("candidatesTokenCount")
        .is_some_and(|v| !v.is_null())
}

fn resolve_candidates_tokens(
    usage_obj: &serde_json::Map<String, Value>,
    raw_prompt: i64,
    tool_use_prompt_tokens: i64,
    thoughts_tokens: i64,
    allow_contentless_zero: bool,
) -> Result<i64, DirectApiError> {
    if let Some(val) = usage_obj.get("candidatesTokenCount")
        && !val.is_null()
    {
        let parsed = val.as_i64().ok_or_else(|| {
            DirectApiError::invalid_response("Invalid usage field 'candidatesTokenCount'")
        })?;
        if parsed < 0 {
            return Err(DirectApiError::invalid_response(
                "Usage field 'candidatesTokenCount' must be non-negative",
            ));
        }
        return Ok(parsed);
    }
    if let Some(total_val) = usage_obj.get("totalTokenCount")
        && !total_val.is_null()
    {
        let total = total_val.as_i64().ok_or_else(|| {
            DirectApiError::invalid_response("Invalid usage field 'totalTokenCount'")
        })?;
        if total < 0 {
            return Err(DirectApiError::invalid_response(
                "Usage field 'totalTokenCount' must be non-negative",
            ));
        }
        let accounted = raw_prompt
            .checked_add(tool_use_prompt_tokens)
            .and_then(|v| v.checked_add(thoughts_tokens))
            .ok_or_else(|| DirectApiError::invalid_response("Google token sum overflowed"))?;
        if accounted == total {
            return Ok(0);
        }
        return Err(DirectApiError::invalid_response(
            "Missing usage field 'candidatesTokenCount' with unreconciled totalTokenCount",
        ));
    }
    if allow_contentless_zero {
        return Ok(0);
    }
    Err(DirectApiError::invalid_response(
        "Missing usage field 'candidatesTokenCount'",
    ))
}

pub(crate) fn parse_response(
    response: &DirectApiHttpResponse,
) -> Result<DirectApiResponse, DirectApiError> {
    if response.status != 200 {
        return Err(DirectApiError::provider_http_status(response.status));
    }
    let root: Value = serde_json::from_slice(&response.body)
        .map_err(|_| DirectApiError::invalid_response("Invalid JSON in Google response"))?;
    if root.get("error").is_some_and(|v| !v.is_null()) {
        return Err(DirectApiError::new(
            "direct_api_provider_error",
            502,
            "Google generateContent returned error payload",
        ));
    }
    let usage_obj = root
        .get("usageMetadata")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            DirectApiError::invalid_response("Missing usageMetadata in Google response")
        })?;
    let raw_prompt = required_non_negative_i64(usage_obj, "promptTokenCount")?;
    let cached = optional_non_negative_i64(usage_obj, "cachedContentTokenCount")?;
    if cached > raw_prompt {
        return Err(DirectApiError::invalid_response(
            "cachedContentTokenCount exceeded promptTokenCount",
        ));
    }
    let thoughts_tokens = optional_non_negative_i64(usage_obj, "thoughtsTokenCount")?;
    let tool_use_prompt_tokens = optional_non_negative_i64(usage_obj, "toolUsePromptTokenCount")?;
    let input_tokens = (raw_prompt - cached)
        .checked_add(tool_use_prompt_tokens)
        .ok_or_else(|| DirectApiError::invalid_response("Google input token sum overflowed"))?;
    let block_reason = root
        .get("promptFeedback")
        .and_then(|pf| pf.get("blockReason"))
        .and_then(Value::as_str);
    let candidate = root
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());
    if candidate.is_none() {
        if let Some(reason) = block_reason {
            let candidates_tokens = resolve_candidates_tokens(
                usage_obj,
                raw_prompt,
                tool_use_prompt_tokens,
                thoughts_tokens,
                true,
            )?;
            let usage = DirectApiTokenUsage {
                input_tokens,
                cache_read_tokens: cached,
                cache_write_tokens: 0,
                cache_write_tokens_by_ttl: None,
                output_tokens: candidates_tokens,
                reasoning_tokens: thoughts_tokens,
            };
            return Ok(DirectApiResponse {
                text: String::new(),
                tool_calls: Vec::new(),
                stop_reason: DirectApiStopReason::Safety,
                stop_reason_detail: Some(reason.to_string()),
                usage,
                provider_payload: None,
            });
        }
        return Err(DirectApiError::invalid_response(
            "Missing candidate in Google response",
        ));
    }
    let candidate = candidate.expect("checked above");
    let finish_reason = candidate.get("finishReason").and_then(Value::as_str);
    let raw_content = candidate.get("content").cloned();
    let parts = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array);
    let explicit_candidates = has_explicit_candidates_tokens(usage_obj);
    let reconciled_total = has_reconciled_total_tokens(
        usage_obj,
        raw_prompt,
        tool_use_prompt_tokens,
        thoughts_tokens,
    );
    let allow_contentless =
        is_contentless_finish_reason(finish_reason, explicit_candidates || reconciled_total);
    let parts_slice = match parts {
        Some(list) => list.as_slice(),
        None if allow_contentless => &[],
        None => {
            return Err(DirectApiError::invalid_response(
                "Missing content parts in Google response",
            ));
        }
    };
    let allow_zero_without_total = parts_slice.is_empty()
        && (is_safety_finish_reason(finish_reason) || block_reason.is_some());
    let candidates_tokens = resolve_candidates_tokens(
        usage_obj,
        raw_prompt,
        tool_use_prompt_tokens,
        thoughts_tokens,
        allow_zero_without_total,
    )?;
    let usage = DirectApiTokenUsage {
        input_tokens,
        cache_read_tokens: cached,
        cache_write_tokens: 0,
        cache_write_tokens_by_ttl: None,
        output_tokens: candidates_tokens,
        reasoning_tokens: thoughts_tokens,
    };
    let mut text_parts = Vec::new();
    let mut tool_calls = Vec::new();
    for (idx, part) in parts_slice.iter().enumerate() {
        let is_thought = part.get("thought").and_then(Value::as_bool) == Some(true);
        if !is_thought && let Some(text) = part.get("text").and_then(Value::as_str) {
            text_parts.push(text);
        }
        if let Some(fc) = part.get("functionCall").and_then(Value::as_object) {
            let name = fc
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| DirectApiError::invalid_response("functionCall missing name"))?;
            let args = fc
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
            let wire_id = fc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string);
            let local_id = wire_id.clone().unwrap_or_else(|| format!("fc-{idx}"));
            tool_calls.push(DirectApiToolCall {
                id: local_id,
                wire_id,
                name: name.to_string(),
                arguments: args,
            });
        }
    }
    let stop_reason = match finish_reason {
        Some("STOP") if !tool_calls.is_empty() => DirectApiStopReason::ToolUse,
        Some("STOP") => DirectApiStopReason::EndTurn,
        Some("MAX_TOKENS") => DirectApiStopReason::MaxTokens,
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII") => {
            DirectApiStopReason::Safety
        }
        _ => DirectApiStopReason::Other,
    };
    Ok(DirectApiResponse {
        text: text_parts.join(""),
        tool_calls,
        stop_reason,
        stop_reason_detail: finish_reason.map(ToString::to_string),
        usage,
        provider_payload: raw_content,
    })
}
