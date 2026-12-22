use af_desk_db::DirectApiTokenUsage;
use serde_json::{Value, json};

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
                        if !tc.id.is_empty() {
                            fc["id"] = Value::String(tc.id.clone());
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
                        if !res.call_id.is_empty() {
                            fr["id"] = Value::String(res.call_id.clone());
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
                    "parameters": tool.input_schema,
                })
            })
            .collect();
        body["tools"] = json!([{"functionDeclarations": decls}]);
    }
    serde_json::to_vec(&body)
        .map_err(|_| DirectApiError::invalid_request("Failed to serialize Google request"))
}

fn required_non_negative_i64(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<i64, DirectApiError> {
    let raw = obj
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| DirectApiError::invalid_response(format!("Missing usage field '{key}'")))?;
    if raw < 0 {
        return Err(DirectApiError::invalid_response(format!(
            "Usage field '{key}' must be non-negative"
        )));
    }
    Ok(raw)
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
    let candidates_tokens = required_non_negative_i64(usage_obj, "candidatesTokenCount")?;
    let thoughts_tokens = optional_non_negative_i64(usage_obj, "thoughtsTokenCount")?;
    let tool_use_prompt_tokens = optional_non_negative_i64(usage_obj, "toolUsePromptTokenCount")?;
    let input_tokens = (raw_prompt - cached)
        .checked_add(tool_use_prompt_tokens)
        .ok_or_else(|| DirectApiError::invalid_response("Google input token sum overflowed"))?;
    let usage = DirectApiTokenUsage {
        input_tokens,
        cache_read_tokens: cached,
        cache_write_tokens: 0,
        output_tokens: candidates_tokens,
        reasoning_tokens: thoughts_tokens,
    };
    let candidate = root
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| DirectApiError::invalid_response("Missing candidate in Google response"))?;
    let raw_content = candidate.get("content").cloned();
    let parts = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            DirectApiError::invalid_response("Missing content parts in Google response")
        })?;
    let mut text_parts = Vec::new();
    let mut tool_calls = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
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
            let id = fc
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("fc-{idx}"));
            tool_calls.push(DirectApiToolCall {
                id,
                name: name.to_string(),
                arguments: args,
            });
        }
    }
    let stop_reason = match candidate.get("finishReason").and_then(Value::as_str) {
        Some("STOP") if !tool_calls.is_empty() => DirectApiStopReason::ToolUse,
        Some("STOP") => DirectApiStopReason::EndTurn,
        Some("MAX_TOKENS") => DirectApiStopReason::MaxTokens,
        Some("SAFETY") => DirectApiStopReason::Safety,
        _ => DirectApiStopReason::Other,
    };
    Ok(DirectApiResponse {
        text: text_parts.join(""),
        tool_calls,
        stop_reason,
        usage,
        provider_payload: raw_content,
    })
}
