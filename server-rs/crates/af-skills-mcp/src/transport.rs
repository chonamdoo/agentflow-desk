use std::io::{self, Read, Write};

use serde_json::Value;

use crate::wire::SkillsWireState;

/// Serves newline-delimited UTF-8 JSON-RPC 2.0 messages over stdio streams.
pub fn serve_stdio<R: Read, W: Write>(
    wire: &SkillsWireState,
    mut reader: R,
    mut writer: W,
) -> io::Result<()> {
    let mut pending = Vec::<u8>::new();
    let mut buf = [0u8; 4096];

    loop {
        let n = reader.read(&mut buf)?;
        if n > 0 {
            pending.extend_from_slice(&buf[..n]);
        }

        while let Some(nl_pos) = pending.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = pending.drain(..=nl_pos).collect();
            let trimmed = line_bytes
                .strip_suffix(b"\n")
                .unwrap_or(&line_bytes)
                .strip_suffix(b"\r")
                .unwrap_or_else(|| line_bytes.strip_suffix(b"\n").unwrap_or(&line_bytes));
            process_line(wire, trimmed, &mut writer)?;
        }

        if n == 0 {
            if !pending.is_empty() {
                let tail = std::mem::take(&mut pending);
                process_line(wire, &tail, &mut writer)?;
            }
            break;
        }
    }

    writer.flush()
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
