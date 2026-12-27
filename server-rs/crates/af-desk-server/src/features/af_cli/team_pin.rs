use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde_json::{Value, json};

pub(crate) const TEAM_YAML_REL_PATH: &str = ".agent-flow/team.yaml";
pub(crate) const CONFLICT_CODE: &str = "composition_conflicts_team_pin";
const TEAM_YAML_MAX_BYTES: usize = 1024 * 1024;
const MAX_INVALID_REASON_CHARS: usize = 240;
const WITHHELD_MESSAGE: &str = "the team pin conflicts with the requested flow; a value in the report is secret-shaped, so its details are withheld — nothing was written; fix the secret-shaped value in .agent-flow/team.yaml and start again";

#[derive(Clone, Copy)]
pub(crate) struct BuiltinPinCatalog {
    pub(crate) is_builtin: fn(&str, u64) -> bool,
    pub(crate) is_default_startable: fn(&str, u64) -> bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TeamCompositionPin {
    None,
    Id { id: String, version: u64 },
    Path { path: String, blob_digest: String },
    Invalid { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeamPinConflict {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) pinned_label: String,
    pub(crate) routable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScalarVal {
    Null,
    Bool,
    Int(i64),
    Float,
    Str(String),
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let single_line: String = text
        .chars()
        .map(|ch| if matches!(ch, '\r' | '\n') { ' ' } else { ch })
        .collect();
    if single_line.chars().count() <= max_chars {
        return single_line;
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = single_line.chars().take(keep).collect();
    out.push('…');
    out
}

fn invalid(reason: impl Into<String>) -> TeamCompositionPin {
    TeamCompositionPin::Invalid {
        reason: truncate_chars(&reason.into(), MAX_INVALID_REASON_CHARS),
    }
}

fn is_clean_text(text: &str) -> bool {
    af_redact::inspect_text_clean(text).is_ok()
}

fn is_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_rel_path(s: &str) -> bool {
    s == "."
        || (!s.is_empty()
            && !s.contains(['\\', '\0'])
            && s.split('/').all(|c| !matches!(c, "" | "." | "..")))
}

fn is_lowercase_hex_64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn looks_int(s: &str) -> bool {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        || s.strip_prefix("0o")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| (b'0'..=b'7').contains(&b)))
        || s.strip_prefix("0x")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn parse_int_value(s: &str) -> Option<i64> {
    if let Some(oct) = s.strip_prefix("0o") {
        i64::from_str_radix(oct, 8).ok()
    } else if let Some(hex) = s.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<i64>().ok()
    }
}

fn looks_float(s: &str) -> bool {
    let stripped = s.strip_prefix(['-', '+']).unwrap_or(s);
    if matches!(
        stripped,
        ".inf" | ".Inf" | ".INF" | ".nan" | ".NaN" | ".NAN"
    ) {
        return true;
    }
    (stripped.contains('.') || stripped.contains(['e', 'E'])) && s.parse::<f64>().is_ok()
}

fn is_token_start(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || matches!(bytes[idx - 1], b' ' | b'\t' | b':' | b',' | b'[' | b'{')
}

fn strip_inline_comment(line: &str) -> Result<&str, &'static str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(b'\'') => {
                if b == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    quote = None;
                }
            }
            Some(b'"') => {
                if b == b'\\' {
                    if i + 1 >= bytes.len() {
                        return Err("unterminated escape sequence in double-quoted string");
                    }
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    quote = None;
                }
            }
            None => {
                if (b == b'\'' || b == b'"') && is_token_start(bytes, i) {
                    quote = Some(b);
                } else if b == b'#' && (i == 0 || bytes[i - 1] == b' ' || bytes[i - 1] == b'\t') {
                    return Ok(line[..i].trim_end());
                }
            }
            _ => {}
        }
        i += 1;
    }
    if quote.is_some() {
        return Err("unterminated quoted string in .agent-flow/team.yaml");
    }
    Ok(line.trim_end())
}

fn scan_forbidden_yaml_syntax(line: &str) -> Result<(), &'static str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(b'\'') => {
                if b == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    quote = None;
                }
            }
            Some(b'"') => {
                if b == b'\\' {
                    if i + 1 >= bytes.len() {
                        return Err("unterminated escape sequence in double-quoted string");
                    }
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    quote = None;
                }
            }
            None => {
                if (b == b'\'' || b == b'"') && is_token_start(bytes, i) {
                    quote = Some(b);
                } else if is_token_start(bytes, i) {
                    if b == b'!' {
                        return Err("YAML tags are unsupported in .agent-flow/team.yaml");
                    }
                    if (b == b'&' || b == b'*')
                        && i + 1 < bytes.len()
                        && !matches!(bytes[i + 1], b' ' | b'\t' | b',' | b']' | b'}')
                    {
                        return Err(
                            "YAML anchors and aliases are unsupported in .agent-flow/team.yaml",
                        );
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

fn leading_indent(line: &str) -> Result<usize, &'static str> {
    let count = line
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    if line.as_bytes()[..count].contains(&b'\t') {
        return Err("tabs are not allowed for indentation in .agent-flow/team.yaml");
    }
    Ok(count)
}

fn doc_marker_tail<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(marker)?;
    if rest.is_empty() {
        Some("")
    } else if rest.starts_with([' ', '\t']) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn is_block_scalar_header(rest: &str) -> bool {
    let s = rest.trim();
    let Some(first) = s.chars().next() else {
        return false;
    };
    if first != '|' && first != '>' {
        return false;
    }
    let tail = &s[1..];
    tail.bytes().all(|b| matches!(b, b'-' | b'+' | b'1'..=b'9')) && tail.len() <= 2
}

fn parse_double_quoted(input: &str) -> Result<(String, &str), &'static str> {
    let rest = input.strip_prefix('"').ok_or("expected opening quote")?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &rest[idx + 1..])),
            '\\' => {
                let (_, esc) = chars.next().ok_or("unterminated escape sequence")?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    _ => return Err("unsupported escape sequence in composition value"),
                }
            }
            _ => out.push(ch),
        }
    }
    Err("unterminated double-quoted string in composition value")
}

fn parse_single_quoted(input: &str) -> Result<(String, &str), &'static str> {
    let rest = input.strip_prefix('\'').ok_or("expected opening quote")?;
    let mut out = String::new();
    let mut chars = rest.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\'' {
            if let Some((_, '\'')) = chars.peek().copied() {
                chars.next();
                out.push('\'');
            } else {
                return Ok((out, &rest[idx + 1..]));
            }
        } else {
            out.push(ch);
        }
    }
    Err("unterminated single-quoted string in composition value")
}

fn parse_key_and_rest(line: &str) -> Result<Option<(String, &str)>, &'static str> {
    if line.starts_with('&') || line.starts_with('*') || line.starts_with('!') {
        return Err("anchors, aliases, and tags are unsupported");
    }
    if line.starts_with('"') {
        let (key, after) = parse_double_quoted(line)?;
        let Some(rest) = after.trim_start().strip_prefix(':') else {
            return Ok(None);
        };
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return Ok(None);
        }
        if key == "<<" {
            return Err("YAML merge keys are unsupported");
        }
        return Ok(Some((key, rest.trim_start())));
    }
    if line.starts_with('\'') {
        let (key, after) = parse_single_quoted(line)?;
        let Some(rest) = after.trim_start().strip_prefix(':') else {
            return Ok(None);
        };
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return Ok(None);
        }
        if key == "<<" {
            return Err("YAML merge keys are unsupported");
        }
        return Ok(Some((key, rest.trim_start())));
    }
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b':' && (i + 1 == bytes.len() || bytes[i + 1] == b' ' || bytes[i + 1] == b'\t') {
            let key = line[..i].trim();
            if key.is_empty() {
                return Err("empty mapping key in .agent-flow/team.yaml");
            }
            if key == "<<" {
                return Err("YAML merge keys are unsupported");
            }
            return Ok(Some((key.to_string(), line[i + 1..].trim_start())));
        }
    }
    Ok(None)
}

fn parse_scalar(raw: &str) -> Result<ScalarVal, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ScalarVal::Null);
    }
    if trimmed.starts_with('&') || trimmed.starts_with('*') || trimmed.starts_with('!') {
        return Err("anchors, aliases, and tags are unsupported in composition");
    }
    if trimmed.starts_with('"') {
        let (val, after) = parse_double_quoted(trimmed)?;
        if !after.trim().is_empty() {
            return Err("unexpected trailing characters after quoted string");
        }
        return Ok(ScalarVal::Str(val));
    }
    if trimmed.starts_with('\'') {
        let (val, after) = parse_single_quoted(trimmed)?;
        if !after.trim().is_empty() {
            return Err("unexpected trailing characters after quoted string");
        }
        return Ok(ScalarVal::Str(val));
    }
    if trimmed.contains(['{', '}', '[', ']', ',']) || trimmed.contains(": ") {
        return Err("nested collections are unsupported inside composition fields");
    }
    if is_block_scalar_header(trimmed) {
        return Err("block scalars are unsupported inside composition fields");
    }
    if matches!(trimmed, "null" | "Null" | "NULL" | "~") {
        return Ok(ScalarVal::Null);
    }
    if matches!(
        trimmed,
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE"
    ) {
        return Ok(ScalarVal::Bool);
    }
    if looks_int(trimmed) {
        let num = parse_int_value(trimmed).ok_or("integer out of range in composition")?;
        return Ok(ScalarVal::Int(num));
    }
    if looks_float(trimmed) {
        return Ok(ScalarVal::Float);
    }
    Ok(ScalarVal::Str(trimmed.to_string()))
}

fn split_flow_entries(inner: &str) -> Result<Vec<&str>, &'static str> {
    let mut parts = Vec::new();
    let bytes = inner.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut saw_comma = false;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(b'\'') => {
                if b == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    quote = None;
                }
            }
            Some(b'"') => {
                if b == b'\\' {
                    if i + 1 >= bytes.len() {
                        return Err("unterminated escape sequence in flow mapping");
                    }
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' if is_token_start(bytes, i) => quote = Some(b),
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or("unbalanced brackets in flow mapping")?;
                }
                b',' if depth == 0 => {
                    let entry = inner[start..i].trim();
                    if entry.is_empty() {
                        return Err("empty entry or consecutive commas in flow mapping");
                    }
                    parts.push(entry);
                    start = i + 1;
                    saw_comma = true;
                }
                _ => {}
            },
            _ => {}
        }
        i += 1;
    }
    if quote.is_some() || depth != 0 {
        return Err("unterminated flow mapping in composition");
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    } else if saw_comma && parts.is_empty() {
        return Err("empty entry in flow mapping");
    }
    Ok(parts)
}

fn parse_flow_mapping(raw: &str) -> Result<Vec<(String, ScalarVal)>, &'static str> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or("invalid flow mapping in composition")?;
    let mut out = Vec::new();
    for entry in split_flow_entries(inner)? {
        let Some((key, rest)) = parse_key_and_rest(entry)? else {
            return Err("invalid entry in composition flow mapping");
        };
        let val = parse_scalar(rest)?;
        out.push((key, val));
    }
    Ok(out)
}

fn parse_block_mapping(
    lines: &[&str],
    parent_indent: usize,
) -> Result<Vec<(String, ScalarVal)>, &'static str> {
    let mut entries = Vec::new();
    let mut base_indent: Option<usize> = None;
    for raw_line in lines {
        let stripped = strip_inline_comment(raw_line)?;
        if stripped.trim().is_empty() {
            continue;
        }
        scan_forbidden_yaml_syntax(stripped)?;
        let indent = leading_indent(stripped)?;
        let expected_indent = match base_indent {
            Some(expected) if indent == expected => expected,
            Some(_) => return Err("unexpected indentation inside composition mapping"),
            None => {
                if indent <= parent_indent {
                    return Err("composition mapping entries must be indented");
                }
                base_indent = Some(indent);
                indent
            }
        };
        let content = &stripped[expected_indent..];
        let Some((key, rest)) = parse_key_and_rest(content)? else {
            return Err("expected mapping entry inside composition");
        };
        if rest.is_empty() {
            return Err("nested or empty value inside composition is unsupported");
        }
        entries.push((key, parse_scalar(rest)?));
    }
    Ok(entries)
}

fn validate_composition_entries(entries: Vec<(String, ScalarVal)>) -> TeamCompositionPin {
    let mut id: Option<String> = None;
    let mut version: Option<u64> = None;
    let mut path: Option<String> = None;
    let mut blob_digest: Option<String> = None;

    for (key, val) in entries {
        match key.as_str() {
            "id" => {
                if id.is_some() {
                    return invalid("duplicate key 'id' in composition");
                }
                match val {
                    ScalarVal::Str(s) if is_name(&s) => id = Some(s),
                    ScalarVal::Str(s) => {
                        return invalid(format!(
                            "composition.id '{s}' must match [a-z0-9-]{{1,64}}"
                        ));
                    }
                    _ => return invalid("composition.id must be a string"),
                }
            }
            "version" => {
                if version.is_some() {
                    return invalid("duplicate key 'version' in composition");
                }
                match val {
                    ScalarVal::Int(n) if n > 0 => version = Some(n as u64),
                    _ => return invalid("composition.version must be a positive integer"),
                }
            }
            "path" => {
                if path.is_some() {
                    return invalid("duplicate key 'path' in composition");
                }
                match val {
                    ScalarVal::Str(s) if is_rel_path(&s) => path = Some(s),
                    ScalarVal::Str(s) => {
                        return invalid(format!(
                            "composition.path '{s}' must be a normalized relative path"
                        ));
                    }
                    _ => return invalid("composition.path must be a string"),
                }
            }
            "blob_digest" => {
                if blob_digest.is_some() {
                    return invalid("duplicate key 'blob_digest' in composition");
                }
                match val {
                    ScalarVal::Str(s) if is_lowercase_hex_64(&s) => blob_digest = Some(s),
                    _ => {
                        return invalid(
                            "composition.blob_digest must be a 64-character lowercase hex string",
                        );
                    }
                }
            }
            other => {
                return invalid(format!("unknown key '{other}' in composition"));
            }
        }
    }

    match (id, version, path, blob_digest) {
        (Some(id), Some(version), None, None) => TeamCompositionPin::Id { id, version },
        (None, None, Some(path), Some(blob_digest)) => {
            TeamCompositionPin::Path { path, blob_digest }
        }
        (Some(_), None, None, _) => invalid("composition with 'id' requires 'version'"),
        (None, _, Some(_), None) => invalid("composition with 'path' requires 'blob_digest'"),
        (Some(_), _, _, Some(_)) => invalid("composition.blob_digest is only allowed with path"),
        (_, Some(_), Some(_), _) => invalid("composition.version is only allowed with id"),
        _ => invalid("composition must name either id and version or path and blob_digest"),
    }
}

const MAX_FLOW_DEPTH: usize = 64;

fn needs_managed_run(id: &str, version: u64) -> bool {
    matches!((id, version), ("parallel", 1) | ("orchestrate", 1))
}

fn is_seq_item_line(content: &str) -> bool {
    content == "-" || content.starts_with("- ") || content.starts_with("-\t")
}

fn skip_flow_ws(s: &str, pos: &mut usize) {
    let bytes = s.as_bytes();
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\n' | b'\r') {
        *pos += 1;
    }
}

fn parse_flow_key_at(s: &str, pos: &mut usize) -> Result<String, &'static str> {
    let rest = &s[*pos..];
    if rest.starts_with('&') || rest.starts_with('*') || rest.starts_with('!') {
        return Err("anchors, aliases, and tags are unsupported in flow mapping");
    }
    let key = if rest.starts_with('"') {
        let (k, after) = parse_double_quoted(rest)?;
        *pos = s.len() - after.len();
        k
    } else if rest.starts_with('\'') {
        let (k, after) = parse_single_quoted(rest)?;
        *pos = s.len() - after.len();
        k
    } else {
        let start = *pos;
        let bytes = s.as_bytes();
        while *pos < bytes.len() {
            let b = bytes[*pos];
            if b == b':'
                && (*pos + 1 == bytes.len()
                    || matches!(bytes[*pos + 1], b' ' | b'\t' | b',' | b'}' | b']'))
            {
                break;
            }
            if matches!(b, b',' | b'{' | b'}' | b'[' | b']') {
                return Err("expected ':' after key in flow mapping");
            }
            *pos += 1;
        }
        s[start..*pos].trim().to_string()
    };
    if key.is_empty() {
        return Err("empty key in flow mapping");
    }
    if key == "<<" {
        return Err("YAML merge keys are unsupported");
    }
    skip_flow_ws(s, pos);
    if !s[*pos..].starts_with(':') {
        return Err("expected ':' after key in flow mapping");
    }
    *pos += 1;
    Ok(key)
}

fn validate_flow_node(s: &str, pos: &mut usize, depth: usize) -> Result<(), &'static str> {
    if depth > MAX_FLOW_DEPTH {
        return Err("flow collection nesting exceeds maximum depth");
    }
    skip_flow_ws(s, pos);
    let bytes = s.as_bytes();
    if *pos >= bytes.len() {
        return Err("unterminated flow collection in .agent-flow/team.yaml");
    }
    match bytes[*pos] {
        b'{' => {
            *pos += 1;
            let mut keys = BTreeSet::new();
            loop {
                skip_flow_ws(s, pos);
                if *pos >= bytes.len() {
                    return Err("unterminated flow mapping in .agent-flow/team.yaml");
                }
                if bytes[*pos] == b'}' {
                    *pos += 1;
                    return Ok(());
                }
                if bytes[*pos] == b',' {
                    return Err("empty entry or consecutive commas in flow mapping");
                }
                let key = parse_flow_key_at(s, pos)?;
                if !keys.insert(key) {
                    return Err("duplicate mapping key in flow mapping");
                }
                skip_flow_ws(s, pos);
                if *pos < bytes.len() && !matches!(bytes[*pos], b',' | b'}') {
                    validate_flow_node(s, pos, depth + 1)?;
                }
                skip_flow_ws(s, pos);
                if *pos >= bytes.len() {
                    return Err("unterminated flow mapping in .agent-flow/team.yaml");
                }
                match bytes[*pos] {
                    b',' => {
                        *pos += 1;
                        skip_flow_ws(s, pos);
                        if *pos < bytes.len() && bytes[*pos] == b',' {
                            return Err("empty entry or consecutive commas in flow mapping");
                        }
                    }
                    b'}' => {
                        *pos += 1;
                        return Ok(());
                    }
                    _ => return Err("expected ',' or '}' in flow mapping"),
                }
            }
        }
        b'[' => {
            *pos += 1;
            loop {
                skip_flow_ws(s, pos);
                if *pos >= bytes.len() {
                    return Err("unterminated flow sequence in .agent-flow/team.yaml");
                }
                if bytes[*pos] == b']' {
                    *pos += 1;
                    return Ok(());
                }
                if bytes[*pos] == b',' {
                    return Err("empty entry or consecutive commas in flow sequence");
                }
                validate_flow_node(s, pos, depth + 1)?;
                skip_flow_ws(s, pos);
                if *pos >= bytes.len() {
                    return Err("unterminated flow sequence in .agent-flow/team.yaml");
                }
                match bytes[*pos] {
                    b',' => {
                        *pos += 1;
                        skip_flow_ws(s, pos);
                        if *pos < bytes.len() && bytes[*pos] == b',' {
                            return Err("empty entry or consecutive commas in flow sequence");
                        }
                    }
                    b']' => {
                        *pos += 1;
                        return Ok(());
                    }
                    _ => return Err("expected ',' or ']' in flow sequence"),
                }
            }
        }
        b'"' => {
            let (_, after) = parse_double_quoted(&s[*pos..])?;
            *pos = s.len() - after.len();
            Ok(())
        }
        b'\'' => {
            let (_, after) = parse_single_quoted(&s[*pos..])?;
            *pos = s.len() - after.len();
            Ok(())
        }
        b'&' | b'*' | b'!' => Err("anchors, aliases, and tags are unsupported in flow collection"),
        _ => {
            while *pos < bytes.len() && !matches!(bytes[*pos], b',' | b'}' | b']') {
                *pos += 1;
            }
            Ok(())
        }
    }
}

fn validate_flow_collection_text(flow: &str) -> Result<(), &'static str> {
    let mut pos = 0usize;
    validate_flow_node(flow, &mut pos, 0)?;
    skip_flow_ws(flow, &mut pos);
    if pos != flow.len() {
        return Err("unexpected trailing characters after flow collection");
    }
    Ok(())
}

fn scan_flow_chunk(
    chunk: &str,
    curly: &mut i32,
    square: &mut i32,
    quote: &mut Option<u8>,
) -> Result<(), &'static str> {
    let bytes = chunk.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        match *quote {
            Some(b'\'') => {
                if b == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    *quote = None;
                }
            }
            Some(b'"') => {
                if b == b'\\' {
                    if i + 1 >= bytes.len() {
                        return Err("unterminated escape sequence in flow collection");
                    }
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    *quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' if is_token_start(bytes, i) => *quote = Some(b),
                b'{' => *curly += 1,
                b'}' => {
                    *curly -= 1;
                    if *curly < 0 {
                        return Err("unbalanced '}' in flow collection");
                    }
                }
                b'[' => *square += 1,
                b']' => {
                    *square -= 1;
                    if *square < 0 {
                        return Err("unbalanced ']' in flow collection");
                    }
                }
                _ => {}
            },
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

fn collect_flow_collection<'a>(
    first: &'a str,
    lines: &'a [&'a str],
    idx: &mut usize,
) -> Result<String, &'static str> {
    let mut buf = String::with_capacity(first.len());
    let mut curly = 0i32;
    let mut square = 0i32;
    let mut quote: Option<u8> = None;

    scan_flow_chunk(first, &mut curly, &mut square, &mut quote)?;
    buf.push_str(first);

    while quote.is_some() || curly > 0 || square > 0 {
        if *idx >= lines.len() {
            return Err("unterminated flow collection in .agent-flow/team.yaml");
        }
        let next = strip_inline_comment(lines[*idx])?;
        *idx += 1;
        scan_forbidden_yaml_syntax(next)?;
        let trimmed = next.trim();
        if !trimmed.is_empty() {
            buf.push(' ');
            scan_flow_chunk(trimmed, &mut curly, &mut square, &mut quote)?;
            buf.push_str(trimmed);
        }
    }
    Ok(buf)
}

fn track_nested_duplicate_key(
    scopes: &mut Vec<(usize, BTreeSet<String>)>,
    indent: usize,
    content: &str,
) -> Result<(), &'static str> {
    let (is_seq_item, item_indent, effective) = match content.strip_prefix('-') {
        Some(rest) if rest.is_empty() || rest.starts_with([' ', '\t']) => {
            let trimmed = rest.trim_start();
            let offset = content.len() - trimmed.len();
            (true, indent + offset, trimmed)
        }
        _ => (false, indent, content),
    };
    if is_seq_item {
        while scopes.last().is_some_and(|(lvl, _)| *lvl >= indent) {
            scopes.pop();
        }
        if effective.is_empty() || effective.starts_with('{') || effective.starts_with('[') {
            return Ok(());
        }
        let Some((key, _)) = parse_key_and_rest(effective)? else {
            return Ok(());
        };
        let mut keys = BTreeSet::new();
        keys.insert(key);
        scopes.push((item_indent, keys));
        return Ok(());
    }
    while scopes.last().is_some_and(|(lvl, _)| *lvl > indent) {
        scopes.pop();
    }
    if effective.starts_with('{') || effective.starts_with('[') {
        return Ok(());
    }
    let Some((key, _)) = parse_key_and_rest(effective)? else {
        return Ok(());
    };
    match scopes.last_mut() {
        Some((lvl, keys)) if *lvl == indent => {
            if !keys.insert(key) {
                return Err("duplicate mapping key in .agent-flow/team.yaml");
            }
        }
        _ => {
            let mut keys = BTreeSet::new();
            keys.insert(key);
            scopes.push((indent, keys));
        }
    }
    Ok(())
}

pub(crate) fn parse_team_composition_yaml(raw: &str) -> TeamCompositionPin {
    if raw.contains('\0') {
        return invalid(".agent-flow/team.yaml contains NUL bytes");
    }
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let lines: Vec<&str> = text.lines().collect();
    let mut idx = 0usize;
    let mut seen_doc_start = false;
    let mut seen_doc_end = false;
    let mut seen_content = false;
    let mut block_scalar_indent: Option<usize> = None;
    let mut root_indent: Option<usize> = None;
    let mut seen_root_keys: BTreeSet<String> = BTreeSet::new();
    let mut latest_root_key_allows_seq = false;
    let mut nested_scopes: Vec<(usize, BTreeSet<String>)> = Vec::new();
    let mut found: Option<TeamCompositionPin> = None;

    while idx < lines.len() {
        let raw_line = lines[idx];
        idx += 1;

        if let Some(parent_lvl) = block_scalar_indent {
            if raw_line.trim().is_empty() {
                continue;
            }
            let indent = match leading_indent(raw_line) {
                Ok(n) => n,
                Err(reason) => return invalid(reason),
            };
            if indent > parent_lvl {
                continue;
            }
            block_scalar_indent = None;
        }

        let stripped = match strip_inline_comment(raw_line) {
            Ok(s) => s,
            Err(reason) => return invalid(reason),
        };
        if stripped.trim().is_empty() {
            continue;
        }
        if let Some(tail) = doc_marker_tail(stripped, "---") {
            if !tail.is_empty() {
                return invalid(
                    "inline content after '---' in .agent-flow/team.yaml is unsupported",
                );
            }
            if seen_doc_start || seen_content || seen_doc_end {
                return invalid("multiple YAML documents in .agent-flow/team.yaml are unsupported");
            }
            seen_doc_start = true;
            continue;
        }
        if let Some(tail) = doc_marker_tail(stripped, "...") {
            if !tail.is_empty() {
                return invalid(
                    "inline content after '...' in .agent-flow/team.yaml is unsupported",
                );
            }
            seen_doc_end = true;
            continue;
        }
        if seen_doc_end {
            return invalid("multiple YAML documents in .agent-flow/team.yaml are unsupported");
        }
        if let Err(reason) = scan_forbidden_yaml_syntax(stripped) {
            return invalid(reason);
        }

        let indent = match leading_indent(stripped) {
            Ok(n) => n,
            Err(reason) => return invalid(reason),
        };
        let expected_root = *root_indent.get_or_insert(indent);
        if indent < expected_root {
            return invalid("inconsistent root indentation in .agent-flow/team.yaml");
        }

        let content = &stripped[indent..];
        if indent > expected_root {
            seen_content = true;
            if let Err(reason) = track_nested_duplicate_key(&mut nested_scopes, indent, content) {
                return invalid(reason);
            }
            let effective = if is_seq_item_line(content) {
                content[1..].trim_start()
            } else {
                content
            };
            if effective.starts_with('{') || effective.starts_with('[') {
                let flow = match collect_flow_collection(effective, &lines, &mut idx) {
                    Ok(flow) => flow,
                    Err(reason) => return invalid(reason),
                };
                if let Err(reason) = validate_flow_collection_text(&flow) {
                    return invalid(reason);
                }
                continue;
            }
            let rest = match parse_key_and_rest(effective) {
                Ok(Some((_, rest))) => Some(rest),
                Ok(None) => is_seq_item_line(content).then_some(effective),
                Err(reason) => return invalid(reason),
            };
            if let Some(rest) = rest {
                if rest.starts_with('{') || rest.starts_with('[') {
                    let flow = match collect_flow_collection(rest, &lines, &mut idx) {
                        Ok(flow) => flow,
                        Err(reason) => return invalid(reason),
                    };
                    if let Err(reason) = validate_flow_collection_text(&flow) {
                        return invalid(reason);
                    }
                } else if is_block_scalar_header(rest) {
                    block_scalar_indent = Some(indent);
                }
            }
            continue;
        }

        if is_seq_item_line(content) {
            if seen_root_keys.is_empty() {
                return invalid("root of .agent-flow/team.yaml must be a mapping");
            }
            if !latest_root_key_allows_seq {
                return invalid(
                    "sequence item requires a preceding parent key in .agent-flow/team.yaml",
                );
            }
            seen_content = true;
            if let Err(reason) = track_nested_duplicate_key(&mut nested_scopes, indent, content) {
                return invalid(reason);
            }
            let effective = content[1..].trim_start();
            if effective.starts_with('{') || effective.starts_with('[') {
                let flow = match collect_flow_collection(effective, &lines, &mut idx) {
                    Ok(flow) => flow,
                    Err(reason) => return invalid(reason),
                };
                if let Err(reason) = validate_flow_collection_text(&flow) {
                    return invalid(reason);
                }
                continue;
            }
            let rest = match parse_key_and_rest(effective) {
                Ok(Some((_, rest))) => Some(rest),
                Ok(None) => Some(effective),
                Err(reason) => return invalid(reason),
            };
            if let Some(rest) = rest {
                if rest.starts_with('{') || rest.starts_with('[') {
                    let flow = match collect_flow_collection(rest, &lines, &mut idx) {
                        Ok(flow) => flow,
                        Err(reason) => return invalid(reason),
                    };
                    if let Err(reason) = validate_flow_collection_text(&flow) {
                        return invalid(reason);
                    }
                } else if is_block_scalar_header(rest) {
                    block_scalar_indent = Some(indent);
                }
            }
            continue;
        }

        nested_scopes.clear();
        latest_root_key_allows_seq = false;
        if content.starts_with('{') {
            return invalid("top-level flow mapping in .agent-flow/team.yaml is unsupported");
        }

        seen_content = true;
        let (key, rest) = match parse_key_and_rest(content) {
            Ok(Some(pair)) => pair,
            Ok(None) => continue,
            Err(reason) => return invalid(reason),
        };

        if !seen_root_keys.insert(key.clone()) {
            return invalid(format!(
                "duplicate top-level key '{key}' in .agent-flow/team.yaml"
            ));
        }

        if key == "schema" {
            match parse_scalar(rest) {
                Ok(ScalarVal::Int(1)) => continue,
                _ => return invalid("schema in .agent-flow/team.yaml must be 1"),
            }
        }

        if key != "composition" {
            latest_root_key_allows_seq = rest.is_empty();
            if rest.starts_with('{') || rest.starts_with('[') {
                let flow = match collect_flow_collection(rest, &lines, &mut idx) {
                    Ok(flow) => flow,
                    Err(reason) => return invalid(reason),
                };
                if let Err(reason) = validate_flow_collection_text(&flow) {
                    return invalid(reason);
                }
            } else if is_block_scalar_header(rest) {
                block_scalar_indent = Some(indent);
            }
            continue;
        }

        if rest.is_empty() {
            let mut block_lines = Vec::new();
            while idx < lines.len() {
                let next_raw = lines[idx];
                if next_raw.trim().is_empty() || next_raw.trim_start().starts_with('#') {
                    block_lines.push(next_raw);
                    idx += 1;
                    continue;
                }
                let next_indent = match leading_indent(next_raw) {
                    Ok(n) => n,
                    Err(reason) => return invalid(reason),
                };
                if next_indent > expected_root {
                    block_lines.push(next_raw);
                    idx += 1;
                    continue;
                }
                break;
            }
            let entries = match parse_block_mapping(&block_lines, expected_root) {
                Ok(entries) => entries,
                Err(reason) => return invalid(reason),
            };
            found = Some(validate_composition_entries(entries));
        } else if rest.starts_with('{') {
            let flow = match collect_flow_collection(rest, &lines, &mut idx) {
                Ok(flow) => flow,
                Err(reason) => return invalid(reason),
            };
            let entries = match parse_flow_mapping(&flow) {
                Ok(entries) => entries,
                Err(reason) => return invalid(reason),
            };
            found = Some(validate_composition_entries(entries));
        } else {
            return invalid(
                "composition must be a mapping with either id and version or path and blob_digest",
            );
        }
    }

    if !seen_root_keys.contains("schema") {
        return invalid("missing required top-level key 'schema' in .agent-flow/team.yaml");
    }

    found.unwrap_or(TeamCompositionPin::None)
}

#[cfg(unix)]
fn open_team_yaml(project_root: &Path) -> Result<Option<fs::File>, TeamCompositionPin> {
    use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
    use rustix::io::Errno;

    let root_fd = match open(
        project_root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return Err(invalid(
                "project root must be a regular directory (symlinks are not allowed)",
            ));
        }
        Err(err) => return Err(invalid(format!("failed to open project root: {err}"))),
    };
    let af_fd = match openat(
        &root_fd,
        ".agent-flow",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return Err(invalid(
                ".agent-flow must be a regular directory (symlinks are not allowed)",
            ));
        }
        Err(err) => return Err(invalid(format!("failed to open .agent-flow: {err}"))),
    };
    let team_fd = match openat(
        &af_fd,
        "team.yaml",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP | Errno::ISDIR) => {
            return Err(invalid(
                ".agent-flow/team.yaml must be a regular file (symlinks are not allowed)",
            ));
        }
        Err(err) => {
            return Err(invalid(format!(
                "failed to open .agent-flow/team.yaml: {err}"
            )));
        }
    };
    match fstat(&team_fd) {
        Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile => {}
        _ => return Err(invalid(".agent-flow/team.yaml must be a regular file")),
    }
    Ok(Some(fs::File::from(team_fd)))
}

#[cfg(not(unix))]
fn open_team_yaml(project_root: &Path) -> Result<Option<fs::File>, TeamCompositionPin> {
    let af_dir = project_root.join(".agent-flow");
    match fs::symlink_metadata(&af_dir) {
        Ok(meta) if !meta.file_type().is_symlink() && meta.is_dir() => {}
        Ok(_) => {
            return Err(invalid(
                ".agent-flow must be a regular directory (symlinks are not allowed)",
            ));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(invalid(format!("failed to inspect .agent-flow: {err}"))),
    }
    let team_path = af_dir.join("team.yaml");
    match fs::symlink_metadata(&team_path) {
        Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {}
        Ok(_) => {
            return Err(invalid(
                ".agent-flow/team.yaml must be a regular file (symlinks are not allowed)",
            ));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(invalid(format!(
                "failed to inspect .agent-flow/team.yaml: {err}"
            )));
        }
    }
    match fs::File::open(&team_path) {
        Ok(file) => Ok(Some(file)),
        Err(err) => Err(invalid(format!(
            "failed to open .agent-flow/team.yaml: {err}"
        ))),
    }
}

pub(crate) fn read_team_composition_pin(project_root: &Path) -> TeamCompositionPin {
    let file = match open_team_yaml(project_root) {
        Ok(Some(file)) => file,
        Ok(None) => return TeamCompositionPin::None,
        Err(pin) => return pin,
    };

    let mut bytes = Vec::new();
    if let Err(err) = file
        .take((TEAM_YAML_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
    {
        return invalid(format!("failed to read .agent-flow/team.yaml: {err}"));
    }
    if bytes.len() > TEAM_YAML_MAX_BYTES {
        return invalid(".agent-flow/team.yaml exceeds maximum size");
    }
    let raw = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => return invalid(".agent-flow/team.yaml is not valid UTF-8"),
    };
    parse_team_composition_yaml(&raw)
}

fn item_version(item: &Value) -> Option<u64> {
    if let Some(yaml) = item["yaml"].as_str() {
        for line in yaml.lines() {
            if let Some(rest) = line.strip_prefix("version:") {
                let value = rest.trim();
                if let Ok(v) = value.parse::<u64>()
                    && v > 0
                {
                    return Some(v);
                }
            }
        }
    }
    if item["source"] == "builtin" {
        Some(1)
    } else {
        None
    }
}

fn withheld_conflict() -> TeamPinConflict {
    TeamPinConflict {
        code: CONFLICT_CODE,
        message: WITHHELD_MESSAGE.to_string(),
        pinned_label: TEAM_YAML_REL_PATH.to_string(),
        routable: false,
    }
}

impl TeamCompositionPin {
    pub(crate) fn matches_item(&self, item: &Value) -> bool {
        match self {
            Self::Id { id, version } => {
                item["source"] == "builtin"
                    && item["id"].as_str() == Some(id.as_str())
                    && item_version(item) == Some(*version)
            }
            Self::None | Self::Path { .. } | Self::Invalid { .. } => false,
        }
    }

    pub(crate) fn check_selector(
        &self,
        source: &str,
        id: &str,
        version: Option<u64>,
        catalog: BuiltinPinCatalog,
    ) -> Option<TeamPinConflict> {
        match self {
            Self::None => None,
            Self::Id {
                id: pin_id,
                version: pin_ver,
            } => {
                if source == "builtin" && id == pin_id && version == Some(*pin_ver) {
                    return None;
                }
                let pinned_label = format!("{pin_id}@{pin_ver}");
                let requested = match version {
                    Some(v) => format!("{id}@{v}"),
                    None => id.to_string(),
                };
                if !is_clean_text(&pinned_label) || !is_clean_text(&requested) {
                    return Some(withheld_conflict());
                }
                let routable = (catalog.is_default_startable)(pin_id, *pin_ver);
                let is_builtin = (catalog.is_builtin)(pin_id, *pin_ver);
                let message = if routable {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition) and the team pin wins; requested {requested} (start without --composition, or with --composition {pin_id}; or change/remove `composition` in {TEAM_YAML_REL_PATH}) — nothing was written"
                    )
                } else if is_builtin && needs_managed_run(pin_id, *pin_ver) {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition) and the team pin wins; requested {requested} ({pinned_label} requires a managed run (`--managed`, Linux) and cannot be started by a PM start or by default: change or remove `composition` in {TEAM_YAML_REL_PATH}) — nothing was written"
                    )
                } else if is_builtin {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition) and the team pin wins; requested {requested} ({pinned_label} is opt-in and is not started by default: pass --composition {pin_id} explicitly, or change/remove `composition` in {TEAM_YAML_REL_PATH}) — nothing was written"
                    )
                } else {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition) and the team pin wins; requested {requested} (this pinned workflow is not available in this project: change or remove `composition` in {TEAM_YAML_REL_PATH}) — nothing was written"
                    )
                };
                Some(TeamPinConflict {
                    code: CONFLICT_CODE,
                    message,
                    pinned_label,
                    routable,
                })
            }
            Self::Path { path, .. } => {
                let pinned_label = format!("the graph at {path}");
                if !is_clean_text(&pinned_label) {
                    return Some(withheld_conflict());
                }
                Some(TeamPinConflict {
                    code: CONFLICT_CODE,
                    message: format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition) and the team pin wins; af start does not run a path-pinned team graph yet: change or remove `composition` in {TEAM_YAML_REL_PATH} to start a kit graph — nothing was written"
                    ),
                    pinned_label,
                    routable: false,
                })
            }
            Self::Invalid { reason } => {
                if !is_clean_text(reason) {
                    return Some(withheld_conflict());
                }
                Some(TeamPinConflict {
                    code: CONFLICT_CODE,
                    message: format!(
                        "could not enforce {TEAM_YAML_REL_PATH} composition pin ({reason}); fix or remove `composition` in {TEAM_YAML_REL_PATH} before starting — nothing was written"
                    ),
                    pinned_label: TEAM_YAML_REL_PATH.to_string(),
                    routable: false,
                })
            }
        }
    }

    pub(crate) fn check_item(
        &self,
        item: &Value,
        catalog: BuiltinPinCatalog,
    ) -> Option<TeamPinConflict> {
        let source = item["source"].as_str().unwrap_or("");
        let id = item["selector"]
            .as_str()
            .or_else(|| item["id"].as_str())
            .unwrap_or("");
        let id_for_match = if source == "builtin" {
            item["id"].as_str().unwrap_or(id)
        } else {
            id
        };
        self.check_selector(source, id_for_match, item_version(item), catalog)
    }

    pub(crate) fn check_default_start(
        &self,
        catalog: BuiltinPinCatalog,
    ) -> Option<TeamPinConflict> {
        match self {
            Self::None => None,
            Self::Id { id, version } => {
                if (catalog.is_default_startable)(id, *version) {
                    return None;
                }
                let pinned_label = format!("{id}@{version}");
                if !is_clean_text(&pinned_label) {
                    return Some(withheld_conflict());
                }
                let message = if (catalog.is_builtin)(id, *version)
                    && needs_managed_run(id, *version)
                {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition), which requires a managed run (`--managed`, Linux) and cannot be started by a PM start or by default; change or remove `composition` in {TEAM_YAML_REL_PATH} — nothing was written"
                    )
                } else if (catalog.is_builtin)(id, *version) {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition), which is opt-in and cannot be started by default; pass --composition {id} explicitly, or change/remove `composition` in {TEAM_YAML_REL_PATH} — nothing was written"
                    )
                } else {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition), which is not available in this project; change or remove `composition` in {TEAM_YAML_REL_PATH} — nothing was written"
                    )
                };
                Some(TeamPinConflict {
                    code: CONFLICT_CODE,
                    message,
                    pinned_label,
                    routable: false,
                })
            }
            Self::Path { .. } | Self::Invalid { .. } => {
                self.check_selector("builtin", "default", None, catalog)
            }
        }
    }

    pub(crate) fn to_json(&self, catalog: BuiltinPinCatalog) -> Value {
        match self {
            Self::None => Value::Null,
            Self::Id { id, version } => {
                let label = format!("{id}@{version}");
                if !is_clean_text(id) || !is_clean_text(&label) {
                    return json!({
                        "kind": "invalid",
                        "label": TEAM_YAML_REL_PATH,
                        "routable": false,
                        "reason": WITHHELD_MESSAGE,
                        "source": TEAM_YAML_REL_PATH,
                    });
                }
                let is_builtin = (catalog.is_builtin)(id, *version);
                let routable = (catalog.is_default_startable)(id, *version);
                let selector = if is_builtin {
                    Value::String(id.clone())
                } else {
                    Value::Null
                };
                let reason = if routable {
                    Value::Null
                } else if is_builtin && needs_managed_run(id, *version) {
                    Value::String(format!(
                        "the team pins {label} ({TEAM_YAML_REL_PATH} composition), which requires a managed run (`--managed`, Linux) and cannot be started by a PM start or by default; change or remove `composition` in {TEAM_YAML_REL_PATH}"
                    ))
                } else if is_builtin {
                    Value::String(format!(
                        "the team pins {label} ({TEAM_YAML_REL_PATH} composition), which is opt-in and cannot be started by default; pass --composition {id} explicitly, or change/remove `composition` in {TEAM_YAML_REL_PATH}"
                    ))
                } else {
                    Value::String(format!(
                        "the team pins {label} ({TEAM_YAML_REL_PATH} composition), which is not available in this project; change or remove `composition` in {TEAM_YAML_REL_PATH}"
                    ))
                };
                json!({
                    "kind": "id",
                    "id": id,
                    "version": version,
                    "selector": selector,
                    "label": label,
                    "routable": routable,
                    "reason": reason,
                    "source": TEAM_YAML_REL_PATH,
                })
            }
            Self::Path { path, blob_digest } => {
                let label = format!("the graph at {path}");
                if !is_clean_text(path) || !is_clean_text(blob_digest) || !is_clean_text(&label) {
                    return json!({
                        "kind": "invalid",
                        "label": TEAM_YAML_REL_PATH,
                        "routable": false,
                        "reason": WITHHELD_MESSAGE,
                        "source": TEAM_YAML_REL_PATH,
                    });
                }
                json!({
                    "kind": "path",
                    "path": path,
                    "blobDigest": blob_digest,
                    "label": label,
                    "routable": false,
                    "reason": format!(
                        "the team pins {label} ({TEAM_YAML_REL_PATH} composition); af start does not run a path-pinned team graph yet: change or remove `composition` in {TEAM_YAML_REL_PATH} to start a kit graph"
                    ),
                    "source": TEAM_YAML_REL_PATH,
                })
            }
            Self::Invalid { reason } => {
                let message = if is_clean_text(reason) {
                    format!(
                        "could not enforce {TEAM_YAML_REL_PATH} composition pin ({reason}); fix or remove `composition` in {TEAM_YAML_REL_PATH}"
                    )
                } else {
                    WITHHELD_MESSAGE.to_string()
                };
                json!({
                    "kind": "invalid",
                    "label": TEAM_YAML_REL_PATH,
                    "routable": false,
                    "reason": message,
                    "source": TEAM_YAML_REL_PATH,
                })
            }
        }
    }

    pub(crate) fn annotate_item(&self, item: &mut Value, catalog: BuiltinPinCatalog) {
        let pinned = self.matches_item(item);
        let conflict = self.check_item(item, catalog);
        let valid = item["valid"] == true;
        if let Some(obj) = item.as_object_mut() {
            obj.insert("pinned".to_string(), Value::Bool(pinned));
            obj.insert(
                "selectable".to_string(),
                Value::Bool(valid && conflict.is_none()),
            );
            if let Some(conflict) = conflict {
                obj.insert(
                    "blockedReason".to_string(),
                    Value::String(conflict.message.clone()),
                );
                obj.insert(
                    "teamPinConflict".to_string(),
                    json!({
                        "code": conflict.code,
                        "message": conflict.message,
                        "pinnedLabel": conflict.pinned_label,
                        "routable": conflict.routable,
                    }),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::{
        BuiltinPinCatalog, CONFLICT_CODE, MAX_INVALID_REASON_CHARS, TeamCompositionPin,
        parse_team_composition_yaml, read_team_composition_pin,
    };

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn is_builtin(id: &str, version: u64) -> bool {
        matches!(
            (id, version),
            ("core-stage1", 1) | ("doc-stage1", 1) | ("parallel", 1) | ("orchestrate", 1)
        )
    }

    fn is_default_startable(id: &str, version: u64) -> bool {
        id == "core-stage1" && version == 1
    }

    const CATALOG: BuiltinPinCatalog = BuiltinPinCatalog {
        is_builtin,
        is_default_startable,
    };

    #[test]
    fn parses_block_flow_and_indented_root_id_pins() {
        let block = "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n";
        assert_eq!(
            parse_team_composition_yaml(block),
            TeamCompositionPin::Id {
                id: "core-stage1".to_string(),
                version: 1,
            }
        );
        let flow = "schema: 1\ncomposition: { id: \"bugfix\", version: 1 }\n";
        assert_eq!(
            parse_team_composition_yaml(flow),
            TeamCompositionPin::Id {
                id: "bugfix".to_string(),
                version: 1,
            }
        );
        let indented_root = "  schema: 1\n  composition:\n    id: core-stage1\n    version: 1\n";
        assert_eq!(
            parse_team_composition_yaml(indented_root),
            TeamCompositionPin::Id {
                id: "core-stage1".to_string(),
                version: 1,
            }
        );
    }

    #[test]
    fn parses_path_pin_and_rejects_malformed_or_forbidden_yaml() {
        let path_pin = format!(
            "schema: 1\ncomposition:\n  path: .agent-flow/compositions/team.yaml\n  blob_digest: '{DIGEST}'\n"
        );
        assert_eq!(
            parse_team_composition_yaml(&path_pin),
            TeamCompositionPin::Path {
                path: ".agent-flow/compositions/team.yaml".to_string(),
                blob_digest: DIGEST.to_string(),
            }
        );

        let upper_digest = DIGEST.to_ascii_uppercase();
        let invalid_cases = [
            format!(
                "schema: 1\ncomposition:\n  path: .agent-flow/compositions/team.yaml\n  blob_digest: '{upper_digest}'\n"
            ),
            format!(
                "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n  blob_digest: {DIGEST}\n"
            ),
            "schema: 1\ncomposition: core-stage1\n".to_string(),
            format!("schema: 1\ncomposition:\n  path: ../escape.yaml\n  blob_digest: {DIGEST}\n"),
            "schema: 1\ncomposition: { id: bugfix, version: 1 }\ncomposition: { id: refactor, version: 1 }\n".to_string(),
            "schema: 1\nschema: 1\n".to_string(),
            "schema: 2\n".to_string(),
            "schema: \"1\"\n".to_string(),
            "schema: 1\ncomposition:\n  id: core-stage1\n  version: \"1\"\n".to_string(),
            "schema: 1\n---\ncomposition: { id: bugfix, version: 1 }\n".to_string(),
            "--- { composition: { id: bugfix, version: 1 } }\n".to_string(),
            "schema: 1\ncomposition: { id: bugfix,, version: 1 }\n".to_string(),
            "schema: 1\ncomposition: { , id: bugfix, version: 1 }\n".to_string(),
            "schema: 1\npolicy_envelope:\n  anchor: &a foo\n  alias: *a\n".to_string(),
            "schema: 1\nprofile: !custom rust\n".to_string(),
            "schema: 1\nskills:\n  - name: a\n    name: b\n".to_string(),
            "composition:\n  id: core-stage1\n  version: 1\n".to_string(),
            "policy_envelope: { owner: a, owner: b }\nschema: 1\n".to_string(),
            "schema: 1\npolicy_envelope: { <<: *a, owner: b }\n".to_string(),
            "schema: 1\nstacks: [\n  { id: a, id: b }\n]\n".to_string(),
            "schema: 1\nstacks:\n- id: a\n  id: b\n".to_string(),
            "schema: 1\nstacks:\n  - {id: a, id: b}\n".to_string(),
            "schema: 1\nstacks:\n- {id: a, id: b}\n".to_string(),
            "schema: 1\nstacks:\n- [{id: a, id: b}]\n".to_string(),
            "schema: 1\n- id: api\n- id: web\n".to_string(),
            "- id: api\n- id: web\n".to_string(),
        ];

        for case in invalid_cases {
            let parsed = parse_team_composition_yaml(&case);
            assert!(
                matches!(parsed, TeamCompositionPin::Invalid { .. }),
                "expected Invalid for: {case:?}, got {parsed:?}"
            );
            if let TeamCompositionPin::Invalid { reason } = parsed {
                assert!(reason.chars().count() <= MAX_INVALID_REASON_CHARS);
            }
        }

        let long_id = "a".repeat(400);
        let parsed =
            parse_team_composition_yaml(&format!("schema: 1\ncomposition:\n  id: {long_id}\n"));
        match parsed {
            TeamCompositionPin::Invalid { reason } => {
                assert!(reason.chars().count() <= MAX_INVALID_REASON_CHARS);
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn handles_apostrophes_nested_keys_and_block_scalars() {
        let yaml = concat!(
            "schema: 1\n",
            "policy_envelope:\n",
            "  note: |\n",
            "    composition: { id: fake, version: 1 }\n",
            "  summary: team's policy # comment\n",
            "skills:\n",
            "  - name: demo\n",
            "    composition: core-stage1@1\n",
            "  - name: demo\n",
            "    composition: bugfix@1\n",
        );
        assert_eq!(parse_team_composition_yaml(yaml), TeamCompositionPin::None);
    }

    #[test]
    fn handles_unindented_sequences_and_multiline_flow_lists() {
        let unindented_seq = concat!(
            "schema: 1\n",
            "stacks:\n",
            "- id: api\n",
            "  profile: rust\n",
            "- id: web\n",
            "  profile: ts\n",
            "composition:\n",
            "  id: core-stage1\n",
            "  version: 1\n",
        );
        assert_eq!(
            parse_team_composition_yaml(unindented_seq),
            TeamCompositionPin::Id {
                id: "core-stage1".to_string(),
                version: 1,
            }
        );

        let multiline_flow_list = concat!(
            "schema: 1\n",
            "stacks: [\n",
            "  {id: a, profile: p, root: .},\n",
            "  {id: b, profile: p, root: b}\n",
            "]\n",
            "composition:\n",
            "  id: bugfix\n",
            "  version: 1\n",
        );
        assert_eq!(
            parse_team_composition_yaml(multiline_flow_list),
            TeamCompositionPin::Id {
                id: "bugfix".to_string(),
                version: 1,
            }
        );

        let nested_flow_attach = "schema: 1\nattach:\n  {core-stage1@1: {work: [stack-rules]}}\n";
        assert_eq!(
            parse_team_composition_yaml(nested_flow_attach),
            TeamCompositionPin::None
        );

        let nested_flow_policy = "schema: 1\npolicy_envelope:\n  {allow_override: [x]}\n";
        assert_eq!(
            parse_team_composition_yaml(nested_flow_policy),
            TeamCompositionPin::None
        );
    }

    #[test]
    fn handles_multiline_flow_mapping_and_opt_in_pins() {
        let multiline = "schema: 1\ncomposition: {\n  id: core-stage1,\n  version: 1,\n}\n";
        assert_eq!(
            parse_team_composition_yaml(multiline),
            TeamCompositionPin::Id {
                id: "core-stage1".to_string(),
                version: 1,
            }
        );

        let opt_in_pin = TeamCompositionPin::Id {
            id: "doc-stage1".to_string(),
            version: 1,
        };
        let pin_json = opt_in_pin.to_json(CATALOG);
        assert_eq!(pin_json["routable"], false);
        assert_eq!(pin_json["selector"], "doc-stage1");
        let default_conflict = opt_in_pin
            .check_default_start(CATALOG)
            .expect("opt-in pin blocks default start");
        assert_eq!(default_conflict.code, CONFLICT_CODE);
        assert!(!default_conflict.routable);
        assert!(default_conflict.message.contains("opt-in"));
        assert!(
            default_conflict
                .message
                .contains("pass --composition doc-stage1 explicitly")
        );
        assert!(
            opt_in_pin
                .check_selector("builtin", "doc-stage1", Some(1), CATALOG)
                .is_none()
        );

        for managed_id in ["parallel", "orchestrate"] {
            let managed_pin = TeamCompositionPin::Id {
                id: managed_id.to_string(),
                version: 1,
            };
            let json = managed_pin.to_json(CATALOG);
            assert_eq!(json["routable"], false);
            assert!(
                json["reason"]
                    .as_str()
                    .unwrap()
                    .contains("requires a managed run")
            );
            assert!(
                !json["reason"]
                    .as_str()
                    .unwrap()
                    .contains("pass --composition")
            );
            let default_err = managed_pin
                .check_default_start(CATALOG)
                .expect("managed pin blocks default start");
            assert!(default_err.message.contains("requires a managed run"));
            assert!(!default_err.message.contains("pass --composition"));
            let conflict_err = managed_pin
                .check_selector("builtin", "bugfix", Some(1), CATALOG)
                .expect("managed pin blocks other flow");
            assert!(conflict_err.message.contains("requires a managed run"));
            assert!(!conflict_err.message.contains("pass --composition"));
        }
    }

    #[test]
    fn checks_conflicts_for_id_path_and_invalid_pins() {
        let pin = TeamCompositionPin::Id {
            id: "core-stage1".to_string(),
            version: 1,
        };
        assert!(pin.check_default_start(CATALOG).is_none());
        let mut ok_item = json!({"source": "builtin", "id": "core-stage1", "selector": "core-stage1", "valid": true, "yaml": "version: 1\n"});
        pin.annotate_item(&mut ok_item, CATALOG);
        assert_eq!(ok_item["pinned"], true);
        assert_eq!(ok_item["selectable"], true);

        let mut conflict_item = json!({"source": "builtin", "id": "bugfix", "selector": "bugfix", "valid": true, "yaml": "version: 1\n"});
        pin.annotate_item(&mut conflict_item, CATALOG);
        assert_eq!(conflict_item["pinned"], false);
        assert_eq!(conflict_item["selectable"], false);
        assert_eq!(conflict_item["teamPinConflict"]["code"], CONFLICT_CODE);

        let mut custom_same_name = json!({"source": "custom", "id": "core-stage1", "selector": ".agent-flow/compositions/core-stage1.yaml", "valid": true});
        pin.annotate_item(&mut custom_same_name, CATALOG);
        assert_eq!(custom_same_name["pinned"], false);
        assert_eq!(custom_same_name["selectable"], false);

        let path_pin = TeamCompositionPin::Path {
            path: ".agent-flow/compositions/team.yaml".to_string(),
            blob_digest: DIGEST.to_string(),
        };
        let path_conflict = path_pin
            .check_default_start(CATALOG)
            .expect("path pin blocks default start");
        assert_eq!(path_conflict.code, CONFLICT_CODE);
        assert!(!path_conflict.routable);
        assert!(path_conflict.message.contains("does not run a path-pinned"));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_team_yaml_and_dir() {
        let root = std::env::temp_dir().join(format!("af-team-pin-{}", uuid::Uuid::new_v4()));
        let outside = root.join("outside.yaml");
        let repo = root.join("repo");
        let af_dir = repo.join(".agent-flow");
        fs::create_dir_all(&af_dir).expect("af_dir");
        fs::write(
            &outside,
            "schema: 1\ncomposition: { id: bugfix, version: 1 }\n",
        )
        .expect("write");

        std::os::unix::fs::symlink(&outside, af_dir.join("team.yaml")).expect("symlink");
        assert!(matches!(
            read_team_composition_pin(&repo),
            TeamCompositionPin::Invalid { .. }
        ));

        fs::remove_dir_all(&af_dir).expect("rm af_dir");
        let outside_dir = root.join("outside-dir");
        fs::create_dir_all(&outside_dir).expect("outside dir");
        std::os::unix::fs::symlink(&outside_dir, &af_dir).expect("dir symlink");
        assert!(matches!(
            read_team_composition_pin(&repo),
            TeamCompositionPin::Invalid { .. }
        ));

        fs::remove_file(&af_dir).expect("rm af_dir symlink");
        fs::create_dir_all(&af_dir).expect("restore af_dir");
        fs::write(
            af_dir.join("team.yaml"),
            "schema: 1\ncomposition: { id: bugfix, version: 1 }\n",
        )
        .expect("restore valid team.yaml");
        assert_eq!(
            read_team_composition_pin(&repo),
            TeamCompositionPin::Id {
                id: "bugfix".to_string(),
                version: 1,
            }
        );

        let repo_link = root.join("repo-link");
        std::os::unix::fs::symlink(&repo, &repo_link).expect("repo symlink");
        assert!(matches!(
            read_team_composition_pin(&repo_link),
            TeamCompositionPin::Invalid { .. }
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
