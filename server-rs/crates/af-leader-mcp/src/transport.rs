use std::io::{self, BufRead, BufReader, Read, Write};

use serde_json::{Value, json};

use crate::tools::LeaderBridgeState;

pub const MAX_STDIO_LINE_BYTES: usize = 1024 * 1024;
const VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

fn is_valid_id(v: &Value) -> bool {
    v.is_string() || v.is_i64() || v.is_u64()
}

pub fn dispatch_request(state: &LeaderBridgeState, req: &Value) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(rpc_err(Value::Null, -32600, "Invalid Request"));
    };
    let raw_id = obj.get("id");
    let eid = raw_id
        .filter(|v| is_valid_id(v))
        .cloned()
        .unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_err(eid, -32600, "jsonrpc must be 2.0"));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(rpc_err(eid, -32600, "Missing method"));
    };
    let id_val = raw_id?;
    if !is_valid_id(id_val) {
        return Some(rpc_err(Value::Null, -32600, "Invalid id"));
    }
    let id = id_val.clone();
    let empty = json!({});
    let params = match obj.get("params") {
        None => &empty,
        Some(v) if v.is_object() => v,
        Some(_) => return Some(rpc_err(id, -32602, "params must be object")),
    };
    let res = match method {
        "initialize" => {
            let v = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|s| VERSIONS.contains(s))
                .unwrap_or("2025-11-25");
            Ok(
                json!({ "protocolVersion": v, "serverInfo": { "name": "af-leader-mcp", "version": env!("CARGO_PKG_VERSION") }, "capabilities": { "tools": { "listChanged": false } } }),
            )
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(LeaderBridgeState::tool_definitions()),
        "tools/call" => handle_tools_call(state, params),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match res {
        Ok(p) => json!({ "jsonrpc": "2.0", "id": id, "result": p }),
        Err((c, m)) => rpc_err(id, c, &m),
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
    match state.call_tool(name, &args) {
        Ok(p) => Ok(tool_ok(p, false)),
        Err(e) if matches!(e.code, "unknown_tool" | "invalid_arguments") => {
            Err((-32602, e.message))
        }
        Err(e) => Ok(tool_ok(e.to_json_value(), true)),
    }
}

fn tool_ok(p: Value, is_err: bool) -> Value {
    let text = serde_json::to_string(&p).unwrap_or_else(|_| "{}".into());
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": p, "isError": is_err })
}

fn rpc_err(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn serve_stdio<R: Read, W: Write>(
    state: &LeaderBridgeState,
    reader: R,
    mut w: W,
) -> io::Result<()> {
    let mut br = BufReader::with_capacity(4096, reader);
    let (mut line, mut over) = (Vec::new(), false);
    loop {
        let avail = br.fill_buf()?;
        if avail.is_empty() {
            if !over && !line.is_empty() {
                process_line(state, line.strip_suffix(b"\r").unwrap_or(&line), &mut w)?;
            }
            break;
        }
        let (consume, emit) = if let Some(nl) = avail.iter().position(|&b| b == b'\n') {
            let big = !over
                && line.len() + nl
                    > MAX_STDIO_LINE_BYTES + usize::from(avail[..nl].ends_with(b"\r"));
            if over {
                over = false;
            } else if !big {
                line.extend_from_slice(&avail[..nl]);
                process_line(state, &line, &mut w)?;
                line.clear();
                if line.capacity() > 64 * 1024 {
                    line = Vec::new();
                }
            }
            (nl + 1, big)
        } else {
            let len = avail.len();
            let allow_cr = line.len() + len == MAX_STDIO_LINE_BYTES + 1 && avail.ends_with(b"\r");
            let big = !over && line.len() + len > MAX_STDIO_LINE_BYTES && !allow_cr;
            if big {
                over = true;
            } else if !over {
                line.extend_from_slice(avail);
            }
            (len, big)
        };
        if emit {
            line = Vec::new();
            write_line(&mut w, &rpc_err(Value::Null, -32600, "Line too large"))?;
        }
        br.consume(consume);
    }
    w.flush()
}

fn process_line<W: Write>(state: &LeaderBridgeState, raw: &[u8], w: &mut W) -> io::Result<()> {
    let Ok(text) = std::str::from_utf8(raw.strip_suffix(b"\r").unwrap_or(raw)) else {
        return write_line(w, &rpc_err(Value::Null, -32700, "Invalid UTF-8"));
    };
    let t = text.trim();
    if t.is_empty() {
        return Ok(());
    }
    match serde_json::from_str::<Value>(t) {
        Ok(req) => {
            if let Some(r) = dispatch_request(state, &req) {
                write_line(w, &r)?;
            }
        }
        Err(e) => write_line(w, &rpc_err(Value::Null, -32700, &format!("Parse: {e}")))?,
    }
    Ok(())
}

fn write_line<W: Write>(w: &mut W, value: &Value) -> io::Result<()> {
    let enc = serde_json::to_string(value).map_err(io::Error::other)?;
    w.write_all(enc.as_bytes())?;
    w.write_all(b"\n")?;
    w.flush()
}
