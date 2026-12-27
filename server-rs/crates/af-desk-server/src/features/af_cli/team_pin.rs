use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::Path;

use serde_json::{Value, json};

pub(crate) const TEAM_YAML_REL_PATH: &str = ".agent-flow/team.yaml";
pub(crate) const CONFLICT_CODE: &str = "composition_conflicts_team_pin";
const TEAM_YAML_MAX_BYTES: usize = 1024 * 1024;
const WITHHELD_MESSAGE: &str = "the team pin conflicts with the requested flow; a value in the report is secret-shaped, so its details are withheld — nothing was written; fix the secret-shaped value in .agent-flow/team.yaml and start again";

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

fn invalid(reason: impl Into<String>) -> TeamCompositionPin {
    TeamCompositionPin::Invalid {
        reason: reason.into(),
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

fn is_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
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
                if b == b'\'' || b == b'"' {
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

fn is_doc_marker(line: &str, marker: &str) -> bool {
    match line.strip_prefix(marker) {
        Some("") => true,
        Some(rest) => rest.starts_with([' ', '\t']),
        None => false,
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
                b'\'' | b'"' => quote = Some(b),
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or("unbalanced brackets in flow mapping")?;
                }
                b',' if depth == 0 => {
                    parts.push(inner[start..i].trim());
                    start = i + 1;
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
        if entry.is_empty() {
            continue;
        }
        let Some((key, rest)) = parse_key_and_rest(entry)? else {
            return Err("invalid entry in composition flow mapping");
        };
        let val = parse_scalar(rest)?;
        out.push((key, val));
    }
    Ok(out)
}

fn parse_block_mapping(lines: &[&str]) -> Result<Vec<(String, ScalarVal)>, &'static str> {
    let mut entries = Vec::new();
    let mut base_indent: Option<usize> = None;
    for raw_line in lines {
        let stripped = strip_inline_comment(raw_line)?;
        if stripped.trim().is_empty() {
            continue;
        }
        let leading_ws = stripped
            .bytes()
            .take_while(|b| *b == b' ' || *b == b'\t')
            .count();
        if stripped.as_bytes()[..leading_ws].contains(&b'\t') {
            return Err("tabs are not allowed for indentation in composition");
        }
        let indent = match base_indent {
            Some(expected) if leading_ws == expected => expected,
            Some(_) => return Err("unexpected indentation inside composition mapping"),
            None => {
                if leading_ws == 0 {
                    return Err("composition mapping entries must be indented");
                }
                base_indent = Some(leading_ws);
                leading_ws
            }
        };
        let content = &stripped[indent..];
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
                    ScalarVal::Str(s) if is_hex_64(&s) => blob_digest = Some(s),
                    _ => {
                        return invalid(
                            "composition.blob_digest must be a 64-character hex string",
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

fn collect_flow_value<'a>(
    first: &'a str,
    lines: &'a [&'a str],
    idx: &mut usize,
) -> Result<String, &'static str> {
    let mut buf = first.to_string();
    loop {
        let mut depth = 0i32;
        let mut quote: Option<u8> = None;
        let bytes = buf.as_bytes();
        let mut i = 0;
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
                    b'\'' | b'"' => quote = Some(b),
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                },
                _ => {}
            }
            i += 1;
        }
        if quote.is_none() && depth == 0 {
            return Ok(buf);
        }
        if quote.is_none() && depth < 0 {
            return Err("unbalanced '}' in composition flow mapping");
        }
        if *idx >= lines.len() {
            return Err("unterminated flow mapping in composition");
        }
        let next = strip_inline_comment(lines[*idx])?;
        *idx += 1;
        if !next.trim().is_empty() {
            buf.push(' ');
            buf.push_str(next.trim());
        }
    }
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
    let mut in_block_scalar = false;
    let mut found: Option<TeamCompositionPin> = None;

    while idx < lines.len() {
        let raw_line = lines[idx];
        idx += 1;

        if in_block_scalar {
            if raw_line.trim().is_empty() || raw_line.starts_with([' ', '\t']) {
                continue;
            }
            in_block_scalar = false;
        }

        let stripped = match strip_inline_comment(raw_line) {
            Ok(s) => s,
            Err(reason) => return invalid(reason),
        };
        if stripped.trim().is_empty() {
            continue;
        }
        if is_doc_marker(stripped, "---") {
            if seen_doc_start || seen_content || seen_doc_end {
                return invalid("multiple YAML documents in .agent-flow/team.yaml are unsupported");
            }
            seen_doc_start = true;
            continue;
        }
        if is_doc_marker(stripped, "...") {
            seen_doc_end = true;
            continue;
        }
        if seen_doc_end {
            return invalid("multiple YAML documents in .agent-flow/team.yaml are unsupported");
        }

        if stripped.starts_with([' ', '\t']) {
            seen_content = true;
            continue;
        }

        if stripped.starts_with('{') {
            return invalid("top-level flow mapping in .agent-flow/team.yaml is unsupported");
        }

        seen_content = true;
        let (key, rest) = match parse_key_and_rest(stripped) {
            Ok(Some(pair)) => pair,
            Ok(None) => continue,
            Err(reason) => return invalid(reason),
        };

        if key != "composition" {
            if is_block_scalar_header(rest) {
                in_block_scalar = true;
            }
            continue;
        }

        if found.is_some() {
            return invalid("duplicate top-level key 'composition' in .agent-flow/team.yaml");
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
                if next_raw.starts_with([' ', '\t']) {
                    block_lines.push(next_raw);
                    idx += 1;
                    continue;
                }
                break;
            }
            let entries = match parse_block_mapping(&block_lines) {
                Ok(entries) => entries,
                Err(reason) => return invalid(reason),
            };
            found = Some(validate_composition_entries(entries));
        } else if rest.starts_with('{') {
            let flow = match collect_flow_value(rest, &lines, &mut idx) {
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

    found.unwrap_or(TeamCompositionPin::None)
}

pub(crate) fn read_team_composition_pin(project_root: &Path) -> TeamCompositionPin {
    let af_dir = project_root.join(".agent-flow");
    match fs::symlink_metadata(&af_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return invalid(
                    ".agent-flow must be a regular directory (symlinks are not allowed)",
                );
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return TeamCompositionPin::None,
        Err(err) => return invalid(format!("failed to inspect .agent-flow: {err}")),
    }

    let team_path = af_dir.join("team.yaml");
    match fs::symlink_metadata(&team_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return invalid(
                    ".agent-flow/team.yaml must be a regular file (symlinks are not allowed)",
                );
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return TeamCompositionPin::None,
        Err(err) => return invalid(format!("failed to inspect .agent-flow/team.yaml: {err}")),
    }

    let Ok(canon_root) = fs::canonicalize(project_root) else {
        return invalid("failed to resolve project root");
    };
    let Ok(canon_team) = fs::canonicalize(&team_path) else {
        return invalid("failed to resolve .agent-flow/team.yaml");
    };
    let expected = canon_root.join(".agent-flow").join("team.yaml");
    if canon_team != expected || !canon_team.starts_with(&canon_root) {
        return invalid(".agent-flow/team.yaml resolves outside the project repository");
    }

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match options.open(&team_path) {
        Ok(file) => file,
        Err(err) => return invalid(format!("failed to open .agent-flow/team.yaml: {err}")),
    };
    match file.metadata() {
        Ok(meta) if meta.is_file() => {}
        _ => return invalid(".agent-flow/team.yaml must be a regular file"),
    }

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
        is_builtin_known: impl Fn(&str, u64) -> bool,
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
                let routable = is_builtin_known(pin_id, *pin_ver);
                let message = if routable {
                    format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition) and the team pin wins; requested {requested} (start without --composition, or with --composition {pin_id}; or change/remove `composition` in {TEAM_YAML_REL_PATH}) — nothing was written"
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
        is_builtin_known: impl Fn(&str, u64) -> bool,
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
        self.check_selector(source, id_for_match, item_version(item), is_builtin_known)
    }

    pub(crate) fn check_default_start(
        &self,
        is_builtin_known: impl Fn(&str, u64) -> bool,
    ) -> Option<TeamPinConflict> {
        match self {
            Self::None => None,
            Self::Id { id, version } => {
                if is_builtin_known(id, *version) {
                    return None;
                }
                let pinned_label = format!("{id}@{version}");
                if !is_clean_text(&pinned_label) {
                    return Some(withheld_conflict());
                }
                Some(TeamPinConflict {
                    code: CONFLICT_CODE,
                    message: format!(
                        "the team pins {pinned_label} ({TEAM_YAML_REL_PATH} composition), which is not available in this project; change or remove `composition` in {TEAM_YAML_REL_PATH} — nothing was written"
                    ),
                    pinned_label,
                    routable: false,
                })
            }
            Self::Path { .. } | Self::Invalid { .. } => {
                self.check_selector("builtin", "default", None, is_builtin_known)
            }
        }
    }

    pub(crate) fn to_json(&self, is_builtin_known: impl Fn(&str, u64) -> bool) -> Value {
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
                let routable = is_builtin_known(id, *version);
                let selector = if routable {
                    Value::String(id.clone())
                } else {
                    Value::Null
                };
                let reason = if routable {
                    Value::Null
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

    pub(crate) fn annotate_item(
        &self,
        item: &mut Value,
        is_builtin_known: impl Fn(&str, u64) -> bool,
    ) {
        let pinned = self.matches_item(item);
        let conflict = self.check_item(item, is_builtin_known);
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
        CONFLICT_CODE, TeamCompositionPin, parse_team_composition_yaml, read_team_composition_pin,
    };

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn builtin(id: &str, version: u64) -> bool {
        id == "core-stage1" && version == 1
    }

    #[test]
    fn parses_block_and_flow_id_pins() {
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
    }

    #[test]
    fn parses_path_pin_and_rejects_mixed_or_malformed_entries() {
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

        let mixed = format!(
            "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n  blob_digest: {DIGEST}\n"
        );
        assert!(matches!(
            parse_team_composition_yaml(&mixed),
            TeamCompositionPin::Invalid { .. }
        ));

        let string_form = "schema: 1\ncomposition: core-stage1\n";
        assert!(matches!(
            parse_team_composition_yaml(string_form),
            TeamCompositionPin::Invalid { .. }
        ));

        let escaped_path =
            format!("schema: 1\ncomposition:\n  path: ../escape.yaml\n  blob_digest: {DIGEST}\n");
        assert!(matches!(
            parse_team_composition_yaml(&escaped_path),
            TeamCompositionPin::Invalid { .. }
        ));

        let dup_top = "schema: 1\ncomposition: { id: bugfix, version: 1 }\ncomposition: { id: refactor, version: 1 }\n";
        assert!(matches!(
            parse_team_composition_yaml(dup_top),
            TeamCompositionPin::Invalid { .. }
        ));

        let quoted_ver = "schema: 1\ncomposition:\n  id: core-stage1\n  version: \"1\"\n";
        assert!(matches!(
            parse_team_composition_yaml(quoted_ver),
            TeamCompositionPin::Invalid { .. }
        ));

        let multi_doc = "schema: 1\n---\ncomposition: { id: bugfix, version: 1 }\n";
        assert!(matches!(
            parse_team_composition_yaml(multi_doc),
            TeamCompositionPin::Invalid { .. }
        ));
    }

    #[test]
    fn ignores_nested_composition_keys_and_block_scalars() {
        let yaml = concat!(
            "schema: 1\n",
            "policy_envelope:\n",
            "  note: |\n",
            "    composition: { id: fake, version: 1 }\n",
            "skills:\n",
            "  - name: demo\n",
            "    composition: core-stage1@1\n",
        );
        assert_eq!(parse_team_composition_yaml(yaml), TeamCompositionPin::None);
    }

    #[test]
    fn checks_conflicts_for_id_path_and_invalid_pins() {
        let pin = TeamCompositionPin::Id {
            id: "core-stage1".to_string(),
            version: 1,
        };
        assert!(pin.check_default_start(builtin).is_none());
        let mut ok_item = json!({"source": "builtin", "id": "core-stage1", "selector": "core-stage1", "valid": true, "yaml": "version: 1\n"});
        pin.annotate_item(&mut ok_item, builtin);
        assert_eq!(ok_item["pinned"], true);
        assert_eq!(ok_item["selectable"], true);

        let mut conflict_item = json!({"source": "builtin", "id": "bugfix", "selector": "bugfix", "valid": true, "yaml": "version: 1\n"});
        pin.annotate_item(&mut conflict_item, builtin);
        assert_eq!(conflict_item["pinned"], false);
        assert_eq!(conflict_item["selectable"], false);
        assert_eq!(conflict_item["teamPinConflict"]["code"], CONFLICT_CODE);

        let mut custom_same_name = json!({"source": "custom", "id": "core-stage1", "selector": ".agent-flow/compositions/core-stage1.yaml", "valid": true});
        pin.annotate_item(&mut custom_same_name, builtin);
        assert_eq!(custom_same_name["pinned"], false);
        assert_eq!(custom_same_name["selectable"], false);

        let path_pin = TeamCompositionPin::Path {
            path: ".agent-flow/compositions/team.yaml".to_string(),
            blob_digest: DIGEST.to_string(),
        };
        let path_conflict = path_pin
            .check_default_start(builtin)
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

        let _ = fs::remove_dir_all(&root);
    }
}
