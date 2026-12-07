use std::borrow::Cow;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};

use serde::Deserialize;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

use crate::tools::LeaderBridgeState;

pub const MAX_STDIO_LINE_BYTES: usize = 1024 * 1024;
const VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

const ERR_LINE_TOO_LARGE: &[u8] =
    b"{\"error\":{\"code\":-32600,\"message\":\"Line too large\"},\"id\":null,\"jsonrpc\":\"2.0\"}\n";
const ERR_INVALID_UTF8: &[u8] =
    b"{\"error\":{\"code\":-32700,\"message\":\"Invalid UTF-8\"},\"id\":null,\"jsonrpc\":\"2.0\"}\n";
const ERR_INVALID_REQUEST: &[u8] =
    b"{\"error\":{\"code\":-32600,\"message\":\"Invalid Request\"},\"id\":null,\"jsonrpc\":\"2.0\"}\n";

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
    let empty = Value::Object(serde_json::Map::new());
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
    let mut br = BufReader::with_capacity(16 * 1024, reader);
    let mut out_buf = Vec::with_capacity(512);
    let (mut line, mut over) = (Vec::new(), false);
    loop {
        let avail = br.fill_buf()?;
        if avail.is_empty() {
            if !over && !line.is_empty() {
                process_line(
                    state,
                    line.strip_suffix(b"\r").unwrap_or(&line),
                    &mut out_buf,
                    &mut w,
                )?;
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
                if line.is_empty() {
                    process_line(state, &avail[..nl], &mut out_buf, &mut w)?;
                } else {
                    line.extend_from_slice(&avail[..nl]);
                    process_line(state, &line, &mut out_buf, &mut w)?;
                    line.clear();
                    if line.capacity() > 64 * 1024 {
                        line = Vec::new();
                    }
                }
                if out_buf.capacity() > 64 * 1024 {
                    out_buf = Vec::with_capacity(512);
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
            write_raw_line(&mut w, ERR_LINE_TOO_LARGE)?;
        }
        br.consume(consume);
    }
    w.flush()
}

fn process_line<W: Write>(
    state: &LeaderBridgeState,
    raw: &[u8],
    out_buf: &mut Vec<u8>,
    w: &mut W,
) -> io::Result<()> {
    let Ok(text) = std::str::from_utf8(raw.strip_suffix(b"\r").unwrap_or(raw)) else {
        return write_raw_line(w, ERR_INVALID_UTF8);
    };
    let t = text.trim();
    if t.is_empty() {
        return Ok(());
    }
    match serde_json::from_str::<ParsedFrame<'_>>(t) {
        Ok(ParsedFrame::NotObject) => write_raw_line(w, ERR_INVALID_REQUEST),
        Ok(ParsedFrame::Object(req)) => dispatch_parsed_object(state, req, out_buf, w),
        Ok(ParsedFrame::Fallback) => process_line_fallback(state, t, out_buf, w),
        Err(e) => write_rpc_err(w, out_buf, None, -32700, &format!("Parse: {e}")),
    }
}

fn process_line_fallback<W: Write>(
    state: &LeaderBridgeState,
    t: &str,
    out_buf: &mut Vec<u8>,
    w: &mut W,
) -> io::Result<()> {
    match serde_json::from_str::<Value>(t) {
        Ok(req) => {
            if let Some(r) = dispatch_request(state, &req) {
                out_buf.clear();
                serde_json::to_writer(&mut *out_buf, &r).map_err(io::Error::other)?;
                out_buf.push(b'\n');
                write_raw_line(w, out_buf)?;
            }
            Ok(())
        }
        Err(e) => write_rpc_err(w, out_buf, None, -32700, &format!("Parse: {e}")),
    }
}

fn dispatch_parsed_object<W: Write>(
    state: &LeaderBridgeState,
    req: RpcObject<'_>,
    out_buf: &mut Vec<u8>,
    w: &mut W,
) -> io::Result<()> {
    let eid = req.id.as_ref().filter(|id| id.is_valid());
    if !req.jsonrpc_ok {
        return write_rpc_err(w, out_buf, eid, -32600, "jsonrpc must be 2.0");
    }
    let Some(method) = req.method else {
        return write_rpc_err(w, out_buf, eid, -32600, "Missing method");
    };
    let Some(id_val) = req.id else {
        return Ok(());
    };
    if !id_val.is_valid() {
        return write_rpc_err(w, out_buf, None, -32600, "Invalid id");
    }
    let (protocol_version, params_value) = match req.params {
        ParamsVal::Missing => (None, None),
        ParamsVal::Invalid => {
            return write_rpc_err(w, out_buf, Some(&id_val), -32602, "params must be object");
        }
        ParamsVal::Object {
            protocol_version,
            value,
        } => (protocol_version, value),
    };
    match method.as_ref() {
        "initialize" => {
            let v = protocol_version.unwrap_or("2025-11-25");
            write_rpc_ok_start(out_buf, &id_val)?;
            out_buf.extend_from_slice(
                b"{\"capabilities\":{\"tools\":{\"listChanged\":false}},\"protocolVersion\":\"",
            );
            out_buf.extend_from_slice(v.as_bytes());
            out_buf
                .extend_from_slice(b"\",\"serverInfo\":{\"name\":\"af-leader-mcp\",\"version\":");
            push_json_str(out_buf, env!("CARGO_PKG_VERSION"))?;
            out_buf.extend_from_slice(b"}}}\n");
            write_raw_line(w, out_buf)
        }
        "ping" => {
            write_rpc_ok_start(out_buf, &id_val)?;
            out_buf.extend_from_slice(b"{}}\n");
            write_raw_line(w, out_buf)
        }
        "tools/list" => {
            write_rpc_ok_start(out_buf, &id_val)?;
            out_buf.extend_from_slice(LeaderBridgeState::tool_definitions_json().as_bytes());
            out_buf.extend_from_slice(b"}\n");
            write_raw_line(w, out_buf)
        }
        "tools/call" => {
            let empty = Value::Object(serde_json::Map::new());
            let params_ref = params_value.as_ref().unwrap_or(&empty);
            match handle_tools_call(state, params_ref) {
                Ok(p) => {
                    write_rpc_ok_start(out_buf, &id_val)?;
                    serde_json::to_writer(&mut *out_buf, &p).map_err(io::Error::other)?;
                    out_buf.extend_from_slice(b"}\n");
                    write_raw_line(w, out_buf)
                }
                Err((c, m)) => write_rpc_err(w, out_buf, Some(&id_val), c, &m),
            }
        }
        other => write_method_not_found(w, out_buf, &id_val, other),
    }
}

fn write_raw_line<W: Write>(w: &mut W, line_with_nl: &[u8]) -> io::Result<()> {
    w.write_all(line_with_nl)?;
    w.flush()
}

fn write_rpc_ok_start(buf: &mut Vec<u8>, id: &RpcId<'_>) -> io::Result<()> {
    buf.clear();
    buf.extend_from_slice(b"{\"id\":");
    push_rpc_id(buf, Some(id))?;
    buf.extend_from_slice(b",\"jsonrpc\":\"2.0\",\"result\":");
    Ok(())
}

fn write_rpc_err<W: Write>(
    w: &mut W,
    buf: &mut Vec<u8>,
    id: Option<&RpcId<'_>>,
    code: i64,
    message: &str,
) -> io::Result<()> {
    buf.clear();
    buf.extend_from_slice(b"{\"error\":{\"code\":");
    push_i64(buf, code);
    buf.extend_from_slice(b",\"message\":");
    push_json_str(buf, message)?;
    buf.extend_from_slice(b"},\"id\":");
    push_rpc_id(buf, id)?;
    buf.extend_from_slice(b",\"jsonrpc\":\"2.0\"}\n");
    write_raw_line(w, buf)
}

fn write_method_not_found<W: Write>(
    w: &mut W,
    buf: &mut Vec<u8>,
    id: &RpcId<'_>,
    method: &str,
) -> io::Result<()> {
    buf.clear();
    buf.extend_from_slice(b"{\"error\":{\"code\":-32601,\"message\":");
    if is_plain_json_str(method) {
        buf.extend_from_slice(b"\"Method not found: ");
        buf.extend_from_slice(method.as_bytes());
        buf.push(b'"');
    } else {
        let full = format!("Method not found: {method}");
        serde_json::to_writer(&mut *buf, &full).map_err(io::Error::other)?;
    }
    buf.extend_from_slice(b"},\"id\":");
    push_rpc_id(buf, Some(id))?;
    buf.extend_from_slice(b",\"jsonrpc\":\"2.0\"}\n");
    write_raw_line(w, buf)
}

fn is_plain_json_str(s: &str) -> bool {
    s.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\')
}

fn push_json_str(buf: &mut Vec<u8>, s: &str) -> io::Result<()> {
    if is_plain_json_str(s) {
        buf.push(b'"');
        buf.extend_from_slice(s.as_bytes());
        buf.push(b'"');
        Ok(())
    } else {
        serde_json::to_writer(&mut *buf, s).map_err(io::Error::other)
    }
}

fn push_rpc_id(buf: &mut Vec<u8>, id: Option<&RpcId<'_>>) -> io::Result<()> {
    match id {
        None | Some(RpcId::Invalid) => {
            buf.extend_from_slice(b"null");
            Ok(())
        }
        Some(RpcId::U64(n)) => {
            push_u64(buf, *n);
            Ok(())
        }
        Some(RpcId::I64(n)) => {
            push_i64(buf, *n);
            Ok(())
        }
        Some(RpcId::Str(s)) => push_json_str(buf, s.as_ref()),
    }
}

fn push_u64(buf: &mut Vec<u8>, mut n: u64) {
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    buf.extend_from_slice(&tmp[i..]);
}

fn push_i64(buf: &mut Vec<u8>, n: i64) {
    if n < 0 {
        buf.push(b'-');
    }
    push_u64(buf, n.unsigned_abs());
}

enum RpcId<'de> {
    Str(Cow<'de, str>),
    I64(i64),
    U64(u64),
    Invalid,
}

impl RpcId<'_> {
    fn is_valid(&self) -> bool {
        !matches!(self, Self::Invalid)
    }
}

enum ParamsVal {
    Missing,
    Invalid,
    Object {
        protocol_version: Option<&'static str>,
        value: Option<Value>,
    },
}

struct RpcObject<'de> {
    jsonrpc_ok: bool,
    method: Option<Cow<'de, str>>,
    id: Option<RpcId<'de>>,
    params: ParamsVal,
}

enum ParsedFrame<'de> {
    NotObject,
    Object(RpcObject<'de>),
    Fallback,
}

impl<'de> Deserialize<'de> for ParsedFrame<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ParsedFrameVisitor)
    }
}

struct StrictSkip;

impl<'de> DeserializeSeed<'de> for StrictSkip {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for StrictSkip {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(StrictSkip)?.is_some() {}
        Ok(())
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        while map.next_key_seed(StrictSkipKey)?.is_some() {
            map.next_value_seed(StrictSkip)?;
        }
        Ok(())
    }
}

struct StrictSkipKey;

impl<'de> DeserializeSeed<'de> for StrictSkipKey {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_str(StrictSkip)
    }
}

struct CowStrSeed;

impl<'de> DeserializeSeed<'de> for CowStrSeed {
    type Value = Cow<'de, str>;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for CowStrSeed {
    type Value = Cow<'de, str>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string")
    }
    fn visit_borrowed_str<E: serde::de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(v))
    }
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(v.to_owned()))
    }
    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
        Ok(Cow::Owned(v))
    }
}

struct ParsedFrameVisitor;

impl<'de> Visitor<'de> for ParsedFrameVisitor {
    type Value = ParsedFrame<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(ParsedFrame::NotObject)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(ParsedFrame::NotObject)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(ParsedFrame::NotObject)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(ParsedFrame::NotObject)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(ParsedFrame::NotObject)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(ParsedFrame::NotObject)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element_seed(StrictSkip)?.is_some() {}
        Ok(ParsedFrame::NotObject)
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut jsonrpc_ok = false;
        let mut method: Option<Cow<'de, str>> = None;
        let mut id: Option<RpcId<'de>> = None;
        let mut params = ParamsVal::Missing;
        let mut params_pruned = false;

        while let Some(key) = map.next_key_seed(CowStrSeed)? {
            match key.as_ref() {
                "jsonrpc" => {
                    jsonrpc_ok = map.next_value_seed(OptCowStr)?.as_deref() == Some("2.0");
                }
                "method" => {
                    if params_pruned {
                        map.next_value_seed(StrictSkip)?;
                        while map.next_key_seed(StrictSkipKey)?.is_some() {
                            map.next_value_seed(StrictSkip)?;
                        }
                        return Ok(ParsedFrame::Fallback);
                    }
                    method = map.next_value_seed(OptCowStr)?;
                }
                "id" => {
                    id = Some(map.next_value_seed(RpcIdSeed)?);
                }
                "params" => {
                    let (parsed_params, pruned) = map.next_value_seed(ParamsSeed {
                        method: method.as_deref(),
                    })?;
                    params = parsed_params;
                    params_pruned = pruned;
                }
                _ => {
                    map.next_value_seed(StrictSkip)?;
                }
            }
        }
        Ok(ParsedFrame::Object(RpcObject {
            jsonrpc_ok,
            method,
            id,
            params,
        }))
    }
}

struct OptCowStr;

impl<'de> DeserializeSeed<'de> for OptCowStr {
    type Value = Option<Cow<'de, str>>;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for OptCowStr {
    type Value = Option<Cow<'de, str>>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
        Ok(Some(Cow::Borrowed(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(Some(Cow::Owned(v.to_owned())))
    }
    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(Some(Cow::Owned(v)))
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element_seed(StrictSkip)?.is_some() {}
        Ok(None)
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        while map.next_key_seed(StrictSkipKey)?.is_some() {
            map.next_value_seed(StrictSkip)?;
        }
        Ok(None)
    }
}

struct RpcIdSeed;

impl<'de> DeserializeSeed<'de> for RpcIdSeed {
    type Value = RpcId<'de>;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for RpcIdSeed {
    type Value = RpcId<'de>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON-RPC id")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(RpcId::Invalid)
    }
    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(RpcId::I64(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(RpcId::U64(v))
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(RpcId::Invalid)
    }
    fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
        Ok(RpcId::Str(Cow::Borrowed(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(RpcId::Str(Cow::Owned(v.to_owned())))
    }
    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(RpcId::Str(Cow::Owned(v)))
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(RpcId::Invalid)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element_seed(StrictSkip)?.is_some() {}
        Ok(RpcId::Invalid)
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        while map.next_key_seed(StrictSkipKey)?.is_some() {
            map.next_value_seed(StrictSkip)?;
        }
        Ok(RpcId::Invalid)
    }
}

struct ParamsSeed<'a> {
    method: Option<&'a str>,
}

impl<'de> DeserializeSeed<'de> for ParamsSeed<'_> {
    type Value = (ParamsVal, bool);
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ParamsSeed<'_> {
    type Value = (ParamsVal, bool);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON-RPC params")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element_seed(StrictSkip)?.is_some() {}
        Ok((ParamsVal::Invalid, false))
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        match self.method {
            Some("initialize") => {
                let mut pv = None;
                let mut pruned = false;
                while let Some(k) = map.next_key_seed(CowStrSeed)? {
                    if k.as_ref() == "protocolVersion" {
                        pv = map
                            .next_value_seed(OptCowStr)?
                            .as_deref()
                            .and_then(|s| VERSIONS.iter().copied().find(|&ver| ver == s));
                    } else {
                        pruned = true;
                        map.next_value_seed(StrictSkip)?;
                    }
                }
                Ok((
                    ParamsVal::Object {
                        protocol_version: pv,
                        value: None,
                    },
                    pruned,
                ))
            }
            Some(m) if m != "tools/call" => {
                let mut pruned = false;
                while map.next_key_seed(StrictSkipKey)?.is_some() {
                    pruned = true;
                    map.next_value_seed(StrictSkip)?;
                }
                Ok((
                    ParamsVal::Object {
                        protocol_version: None,
                        value: None,
                    },
                    pruned,
                ))
            }
            _ => {
                let mut obj = serde_json::Map::new();
                while let Some((k, v)) = map.next_entry::<String, Value>()? {
                    obj.insert(k, v);
                }
                let pv = obj
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .and_then(|s| VERSIONS.iter().copied().find(|&v| v == s));
                Ok((
                    ParamsVal::Object {
                        protocol_version: pv,
                        value: (!obj.is_empty()).then_some(Value::Object(obj)),
                    },
                    false,
                ))
            }
        }
    }
}
