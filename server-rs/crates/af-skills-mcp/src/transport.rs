use std::io::{self, Read, Write};

use serde_json::Value;

use crate::wire::SkillsWireState;

pub const MAX_STDIO_LINE_BYTES: usize = 1024 * 1024;
const STDIO_IDLE_SHRINK_THRESHOLD: usize = 64 * 1024;

/// Serves newline-delimited UTF-8 JSON-RPC 2.0 messages over stdio streams.
pub fn serve_stdio<R: Read, W: Write>(
    wire: &SkillsWireState,
    mut reader: R,
    mut writer: W,
) -> io::Result<()> {
    let mut pending = Vec::<u8>::new();
    let mut skipping_oversized = false;
    let mut buf = [0u8; 4096];

    loop {
        let n = reader.read(&mut buf)?;
        let mut chunk = &buf[..n];

        while !chunk.is_empty() {
            if let Some(nl_pos) = chunk.iter().position(|&b| b == b'\n') {
                let segment = &chunk[..nl_pos];
                chunk = &chunk[nl_pos + 1..];

                if skipping_oversized {
                    skipping_oversized = false;
                    continue;
                }

                let (pend_len, seg_trimmed) = match segment.strip_suffix(b"\r") {
                    Some(stripped) => (pending.len(), stripped),
                    None if segment.is_empty() && pending.ends_with(b"\r") => {
                        (pending.len() - 1, segment)
                    }
                    None => (pending.len(), segment),
                };

                if pend_len.saturating_add(seg_trimmed.len()) > MAX_STDIO_LINE_BYTES {
                    clear_and_release(&mut pending);
                    write_oversized_line_error(&mut writer)?;
                } else if pending.is_empty() {
                    process_line(wire, seg_trimmed, &mut writer)?;
                } else {
                    pending.truncate(pend_len);
                    pending.extend_from_slice(seg_trimmed);
                    process_line(wire, &pending, &mut writer)?;
                    pending.clear();
                    if pending.capacity() > STDIO_IDLE_SHRINK_THRESHOLD {
                        pending.shrink_to(0);
                    }
                }
            } else {
                if !skipping_oversized {
                    let new_len = pending.len().saturating_add(chunk.len());
                    let allow_trailing_cr =
                        new_len == MAX_STDIO_LINE_BYTES + 1 && chunk.ends_with(b"\r");
                    if new_len > MAX_STDIO_LINE_BYTES && !allow_trailing_cr {
                        clear_and_release(&mut pending);
                        skipping_oversized = true;
                        write_oversized_line_error(&mut writer)?;
                    } else {
                        pending.extend_from_slice(chunk);
                    }
                }
                break;
            }
        }

        if n == 0 {
            if !skipping_oversized && !pending.is_empty() {
                if pending.len() > MAX_STDIO_LINE_BYTES {
                    clear_and_release(&mut pending);
                    write_oversized_line_error(&mut writer)?;
                } else {
                    let tail = std::mem::take(&mut pending);
                    process_line(wire, &tail, &mut writer)?;
                }
            }
            break;
        }
    }

    writer.flush()
}

fn clear_and_release(buf: &mut Vec<u8>) {
    buf.clear();
    buf.shrink_to(0);
}

fn write_oversized_line_error<W: Write>(writer: &mut W) -> io::Result<()> {
    let err = serde_json::json!({
        "jsonrpc": "2.0",
        "id": Value::Null,
        "error": {
            "code": -32600,
            "message": format!("Request line exceeds maximum size of {MAX_STDIO_LINE_BYTES} bytes")
        }
    });
    write_json_line(writer, &err)
}

fn process_line<W: Write>(wire: &SkillsWireState, line: &[u8], writer: &mut W) -> io::Result<()> {
    let Ok(text) = std::str::from_utf8(line) else {
        let err = serde_json::json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": { "code": -32700, "message": "Invalid UTF-8 JSON-RPC line" }
        });
        write_json_line(writer, &err)?;
        return Ok(());
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let req: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(err) => {
            let rpc = serde_json::json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {err}") }
            });
            write_json_line(writer, &rpc)?;
            return Ok(());
        }
    };

    if let Some(resp) = wire.dispatch_request(&req) {
        write_json_line(writer, &resp)?;
    }
    Ok(())
}

fn write_json_line<W: Write>(writer: &mut W, value: &Value) -> io::Result<()> {
    let encoded = serde_json::to_string(value)
        .map_err(|err| io::Error::other(format!("Failed to serialize JSON-RPC response: {err}")))?;
    writer.write_all(encoded.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}
