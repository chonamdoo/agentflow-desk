use std::io::{BufRead, Write};

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonRef, JsonValue};

pub const DEFAULT_MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ALLOWED_LINE_BYTES: usize = 64 * 1024 * 1024;

pub fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_line_bytes: usize,
    buffer: &mut Vec<u8>,
) -> ExecResult<bool> {
    buffer.clear();
    loop {
        let available = reader.fill_buf().map_err(|err| {
            ExecError::io(error::io_err_msg("failed reading rpc stream", "", &err))
        })?;
        if available.is_empty() {
            if buffer.is_empty() {
                return Ok(false);
            }
            if buffer.last() == Some(&b'\r') {
                buffer.pop();
            }
            return Ok(true);
        }

        if let Some(newline_pos) = available.iter().position(|&byte| byte == b'\n') {
            if buffer.len() + newline_pos > max_line_bytes {
                return Err(ExecError::new(
                    "line_too_long",
                    error::msg_with_u64(
                        "rpc frame line exceeds max_line_bytes (",
                        max_line_bytes as u64,
                        ")",
                    ),
                    2,
                ));
            }
            buffer.extend_from_slice(&available[..newline_pos]);
            reader.consume(newline_pos + 1);
            if buffer.last() == Some(&b'\r') {
                buffer.pop();
            }
            return Ok(true);
        }

        let chunk_len = available.len();
        if buffer.len() + chunk_len > max_line_bytes {
            return Err(ExecError::new(
                "line_too_long",
                error::msg_with_u64(
                    "rpc frame line exceeds max_line_bytes (",
                    max_line_bytes as u64,
                    ")",
                ),
                2,
            ));
        }
        buffer.extend_from_slice(available);
        reader.consume(chunk_len);
    }
}

fn is_valid_rpc_id_ref(value: &JsonRef<'_>) -> bool {
    matches!(
        value,
        JsonRef::String(_) | JsonRef::Number(_) | JsonRef::Null
    )
}

fn invalid_rpc(msg: impl Into<String>) -> ExecError {
    ExecError::new("invalid_rpc", msg, 2)
}

pub fn validate_jsonrpc_ref<'a>(value: JsonRef<'a>) -> ExecResult<JsonRef<'a>> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid_rpc("json-rpc 2.0 frame must be a json object"))?;

    let mut jsonrpc_val: Option<&JsonRef<'_>> = None;
    let mut method_val: Option<&JsonRef<'_>> = None;
    let mut has_result = false;
    let mut error_val: Option<&JsonRef<'_>> = None;
    let mut id_val: Option<&JsonRef<'_>> = None;
    let mut params_val: Option<&JsonRef<'_>> = None;

    for (k, v) in map {
        match k.as_ref() {
            "jsonrpc" => jsonrpc_val = Some(v),
            "method" => method_val = Some(v),
            "result" => has_result = true,
            "error" => error_val = Some(v),
            "id" => id_val = Some(v),
            "params" => params_val = Some(v),
            _ => {}
        }
    }

    if jsonrpc_val.and_then(JsonRef::as_str) != Some("2.0") {
        return Err(invalid_rpc(
            "json-rpc 2.0 frame must contain \"jsonrpc\":\"2.0\"",
        ));
    }

    let has_error = error_val.is_some();

    if let Some(method_ref) = method_val {
        if has_result || has_error {
            return Err(invalid_rpc(
                "json-rpc 2.0 request cannot contain 'result' or 'error'",
            ));
        }
        let method = method_ref
            .as_str()
            .ok_or_else(|| invalid_rpc("'method' must be a string"))?;
        if method.is_empty() {
            return Err(invalid_rpc("'method' must not be empty"));
        }
        if let Some(id) = id_val
            && !is_valid_rpc_id_ref(id)
        {
            return Err(invalid_rpc("'id' must be string, number, or null"));
        }
        if let Some(params) = params_val
            && !params.is_array()
            && !params.is_object()
        {
            return Err(invalid_rpc("'params' must be an array or object"));
        }
        return Ok(value);
    }

    if has_result == has_error {
        return Err(invalid_rpc(
            "json-rpc 2.0 response must contain exactly one of 'result' or 'error'",
        ));
    }
    let id = id_val.ok_or_else(|| invalid_rpc("json-rpc 2.0 response requires 'id'"))?;
    if !is_valid_rpc_id_ref(id) {
        return Err(invalid_rpc("'id' must be string, number, or null"));
    }

    if let Some(err_val) = error_val {
        let err_obj = err_val
            .as_object()
            .ok_or_else(|| invalid_rpc("json-rpc 2.0 'error' must be an object"))?;
        let Some(code) = json::obj_get(err_obj, "code").and_then(JsonRef::as_i64) else {
            return Err(invalid_rpc(
                "json-rpc 2.0 error object requires integer 'code'",
            ));
        };
        if !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&code) {
            return Err(invalid_rpc(
                "json-rpc 2.0 error object requires integer 'code'",
            ));
        }
        if json::obj_get(err_obj, "message")
            .and_then(JsonRef::as_str)
            .is_none()
        {
            return Err(invalid_rpc(
                "json-rpc 2.0 error object requires string 'message'",
            ));
        }
    }

    Ok(value)
}

pub fn validate_jsonrpc_line(line: &str) -> ExecResult<JsonValue> {
    let value = json::parse_borrowed(line)?;
    validate_jsonrpc_ref(value).map(JsonRef::into_owned)
}

fn process_rpc_line<W: Write>(
    bytes: &[u8],
    encoded: &mut String,
    writer: &mut W,
    frames: &mut u64,
) -> ExecResult<()> {
    if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Ok(());
    }
    let Ok(line) = std::str::from_utf8(bytes) else {
        return Ok(());
    };
    let Ok(value) = json::parse_borrowed(line) else {
        return Ok(());
    };
    if !value.is_object() {
        return Ok(());
    }
    let Ok(validated) = validate_jsonrpc_ref(value) else {
        return Ok(());
    };
    encoded.clear();
    validated.write_sorted_to(encoded);
    encoded.push('\n');
    writer
        .write_all(encoded.as_bytes())
        .map_err(|err| ExecError::io(error::io_err_msg("failed writing rpc frame", "", &err)))?;
    *frames += 1;
    Ok(())
}

pub fn frame_stream<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    max_line_bytes: usize,
) -> ExecResult<u64> {
    if max_line_bytes < 2 {
        return Err(ExecError::invalid_args(
            "--max-line-bytes must be at least 2",
        ));
    }
    if max_line_bytes > MAX_ALLOWED_LINE_BYTES {
        return Err(ExecError::invalid_args(error::msg_with_u64(
            "--max-line-bytes must not exceed ",
            MAX_ALLOWED_LINE_BYTES as u64,
            "",
        )));
    }

    let mut buffer = Vec::new();
    let mut encoded = String::with_capacity(256);
    let mut frames = 0u64;

    loop {
        let available = reader.fill_buf().map_err(|err| {
            ExecError::io(error::io_err_msg("failed reading rpc stream", "", &err))
        })?;
        if available.is_empty() {
            if !buffer.is_empty() {
                if buffer.last() == Some(&b'\r') {
                    buffer.pop();
                }
                process_rpc_line(&buffer, &mut encoded, writer, &mut frames)?;
                buffer.clear();
            }
            break;
        }
        if let Some(newline_pos) = available.iter().position(|&byte| byte == b'\n') {
            if buffer.len() + newline_pos > max_line_bytes {
                return Err(ExecError::new(
                    "line_too_long",
                    error::msg_with_u64(
                        "rpc frame line exceeds max_line_bytes (",
                        max_line_bytes as u64,
                        ")",
                    ),
                    2,
                ));
            }
            if buffer.is_empty() {
                let slice = if newline_pos > 0 && available[newline_pos - 1] == b'\r' {
                    &available[..newline_pos - 1]
                } else {
                    &available[..newline_pos]
                };
                process_rpc_line(slice, &mut encoded, writer, &mut frames)?;
            } else {
                buffer.extend_from_slice(&available[..newline_pos]);
                if buffer.last() == Some(&b'\r') {
                    buffer.pop();
                }
                process_rpc_line(&buffer, &mut encoded, writer, &mut frames)?;
                buffer.clear();
            }
            reader.consume(newline_pos + 1);
            continue;
        }
        let chunk_len = available.len();
        if buffer.len() + chunk_len > max_line_bytes {
            return Err(ExecError::new(
                "line_too_long",
                error::msg_with_u64(
                    "rpc frame line exceeds max_line_bytes (",
                    max_line_bytes as u64,
                    ")",
                ),
                2,
            ));
        }
        buffer.extend_from_slice(available);
        reader.consume(chunk_len);
    }

    writer
        .flush()
        .map_err(|err| ExecError::io(error::io_err_msg("failed flushing rpc output", "", &err)))?;
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frames_valid_request_notification_and_responses() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"text":"hi"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"not found"}}"#,
            "\n"
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut output = Vec::new();
        let count = frame_stream(&mut reader, &mut output, DEFAULT_MAX_LINE_BYTES)
            .expect("valid rpc stream");
        assert_eq!(count, 4);
        let text = String::from_utf8(output).expect("utf8");
        assert_eq!(text.lines().count(), 4);
    }

    #[test]
    fn skips_non_json_and_non_object_stdout_noise_lines() {
        let mut input = Vec::new();
        input.extend_from_slice(b"[debug] booting acp server\n");
        input.extend_from_slice(b"   \n");
        input.extend_from_slice(b"12345\n");
        input.extend_from_slice(br#""banner""#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(br#"{"level":"info"}"#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(br#"{"id":1,"result":{}}"#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(b"\xff\xfe\n");
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(b"warning: trailing noise\n");
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#);
        input.extend_from_slice(b"\n");
        let mut reader = Cursor::new(input);
        let mut output = Vec::new();
        let count = frame_stream(&mut reader, &mut output, DEFAULT_MAX_LINE_BYTES)
            .expect("noise lines should be skipped cleanly");
        assert_eq!(count, 2);
        let text = String::from_utf8(output).expect("utf8");
        assert_eq!(
            text,
            "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"ping\"}\n{\"id\":1,\"jsonrpc\":\"2.0\",\"result\":{\"ok\":true}}\n"
        );
    }

    #[test]
    fn rejects_oversized_line_and_excessive_max_line_bytes() {
        let huge = vec![b'a'; 2048];
        let mut reader = Cursor::new(huge);
        let mut output = Vec::new();
        let err = frame_stream(&mut reader, &mut output, 128).expect_err("must reject long line");
        assert_eq!(err.code, "line_too_long");
        assert!(output.is_empty());

        let mut empty_reader = Cursor::new(b"" as &[u8]);
        let bound_err = frame_stream(&mut empty_reader, &mut output, MAX_ALLOWED_LINE_BYTES + 1)
            .expect_err("must reject excessive max_line_bytes");
        assert_eq!(bound_err.code, "invalid_args");
    }

    #[test]
    fn rejects_invalid_jsonrpc_shapes() {
        assert!(validate_jsonrpc_line(r#"{"jsonrpc":"1.0","method":"ping"}"#).is_err());
        assert!(validate_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1}"#).is_err());
        assert!(
            validate_jsonrpc_line(
                r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{"code":1,"message":"x"}}"#
            )
            .is_err()
        );
        assert!(
            validate_jsonrpc_line(
                r#"{"jsonrpc":"2.0","id":1,"error":{"code":"bad","message":"x"}}"#
            )
            .is_err()
        );
    }
}
