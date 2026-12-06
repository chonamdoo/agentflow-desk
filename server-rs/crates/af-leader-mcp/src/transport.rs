use std::io::{self, BufRead, BufReader, Read, Write};

use serde_json::{Value, json};

use crate::tools::LeaderBridgeState;

pub const SERVER_NAME: &str = "af-leader-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAX_STDIO_LINE_BYTES: usize = 1024 * 1024;
const SUPPORTED_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const DEFAULT_VERSION: &str = "2025-11-25";

pub fn dispatch_request(state: &LeaderBridgeState, req: &Value) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        let id = obj.get("id").cloned().unwrap_or(Value::Null);
        return Some(rpc_error(id, -32600, "jsonrpc must be 2.0"));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        let id = obj.get("id").cloned().unwrap_or(Value::Null);
        return Some(rpc_error(id, -32600, "Missing method"));
    };
    if !obj.contains_key("id") {
        return None;
    }
    let Some(id) = obj.get("id").filter(|v| !v.is_null()).cloned() else {
        return Some(rpc_error(Value::Null, -32600, "id must not be null"));
    };
    let empty = json!({});
    let params = match obj.get("params") {
        None => &empty,
        Some(v) if v.is_object() => v,
        Some(_) => return Some(rpc_error(id, -32602, "params must be an object")),
    };
    let res = match method {
        "initialize" => {
            let ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| SUPPORTED_VERSIONS.contains(v))
                .unwrap_or(DEFAULT_VERSION);
            Ok(
                json!({ "protocolVersion": ver, "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION }, "capabilities": { "tools": { "listChanged": false } } }),
            )
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(LeaderBridgeState::tool_definitions()),
        "tools/call" => handle_tools_call(state, params),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match res {
        Ok(payload) => json!({ "jsonrpc": "2.0", "id": id, "result": payload }),
        Err((code, msg)) => rpc_error(id, code, &msg),
    })
}

fn handle_tools_call(state: &LeaderBridgeState, params: &Value) -> Result<Value, (i64, String)> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err((-32602, "tools/call requires string 'name'".into()));
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let (payload, is_err) = match state.call_tool(name, &args) {
        Ok(p) => (p, false),
        Err(e) => (e.to_json_value(), true),
    };
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    Ok(
        json!({ "content": [{ "type": "text", "text": text }], "structuredContent": payload, "isError": is_err }),
    )
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn serve_stdio<R: Read, W: Write>(
    state: &LeaderBridgeState,
    reader: R,
    mut writer: W,
) -> io::Result<()> {
    let mut br = BufReader::new(reader);
    let mut buf = Vec::new();
    while {
        buf.clear();
        br.read_until(b'\n', &mut buf)? > 0
    } {
        let stripped = buf.strip_suffix(b"\n").unwrap_or(&buf);
        let line = stripped.strip_suffix(b"\r").unwrap_or(stripped);
        let resp = if line.len() > MAX_STDIO_LINE_BYTES {
            Some(rpc_error(Value::Null, -32600, "Line too large"))
        } else if let Ok(text) = std::str::from_utf8(line) {
            let t = text.trim();
            if t.is_empty() {
                None
            } else {
                match serde_json::from_str::<Value>(t) {
                    Ok(req) => dispatch_request(state, &req),
                    Err(e) => Some(rpc_error(Value::Null, -32700, &format!("Parse error: {e}"))),
                }
            }
        } else {
            Some(rpc_error(Value::Null, -32700, "Invalid UTF-8"))
        };
        if let Some(r) = resp {
            let encoded = serde_json::to_string(&r).map_err(io::Error::other)?;
            writer.write_all(encoded.as_bytes())?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    writer.flush()
}
