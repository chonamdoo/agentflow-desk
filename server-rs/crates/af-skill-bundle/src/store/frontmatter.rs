use serde_json::{Map, Number, Value};

use crate::SkillBundleError;
use crate::store::paths::validate_skill_name;
use crate::store::{MAX_DESCRIPTION_CHARS, MAX_FRONTMATTER_BYTES, SKILL_MD};
use crate::yaml_scalar::{
    contains_forbidden_body_unicode, contains_forbidden_unicode, scan_quoted,
};

const DELIMITER: &str = "---";
const MAX_DEPTH: usize = 8;
const INDICATOR_STARTS: &[char] = &[
    '[', '{', '|', '>', '&', '*', '!', '%', '@', '`', ']', '}', ',',
];

/// Frontmatter of a stored `SKILL.md`: required string `name` and `description` plus the exact parsed mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillFrontmatter {
    pub name: String,
    pub description: String,
    pub fields: Map<String, Value>,
}

struct Line<'a> {
    indent: usize,
    text: &'a str,
}

fn invalid(message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected("invalid_frontmatter", message)
}

fn unsupported(what: &str, text: &str) -> SkillBundleError {
    invalid(format!("Unsupported YAML ({what}): {text}"))
}

fn strip_line_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn split_frontmatter(text: &str) -> Result<(Vec<&str>, &str), SkillBundleError> {
    let mut lines = text.split_inclusive('\n');
    if lines.next().map(strip_line_ending) != Some(DELIMITER) {
        return Err(invalid(format!(
            "{SKILL_MD} must start with a '---' frontmatter delimiter"
        )));
    }
    let mut consumed = text.find('\n').map_or(text.len(), |index| index + 1);
    let mut block = Vec::new();
    for line in lines {
        consumed += line.len();
        let content = strip_line_ending(line);
        if content == DELIMITER {
            return Ok((block, &text[consumed..]));
        }
        block.push(content);
    }
    Err(invalid(format!(
        "{SKILL_MD} frontmatter is missing the closing '---'"
    )))
}

fn reject_line_separators(text: &str) -> Result<(), SkillBundleError> {
    if text.contains(['\u{2028}', '\u{2029}']) {
        return Err(invalid(
            "Line and paragraph separators are not allowed in frontmatter",
        ));
    }
    Ok(())
}

fn lex<'a>(block: impl IntoIterator<Item = &'a str>) -> Result<Vec<Line<'a>>, SkillBundleError> {
    let mut out = Vec::new();
    for raw in block {
        reject_line_separators(raw)?;
        let content = raw.trim_start_matches(' ');
        let trimmed = content.trim_end();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if content.starts_with('\t') || trimmed.contains('\t') {
            return Err(invalid("Tabs are not allowed in frontmatter"));
        }
        if trimmed == "..." {
            return Err(unsupported("document marker", trimmed));
        }
        out.push(Line {
            indent: raw.len() - content.len(),
            text: trimmed,
        });
    }
    Ok(out)
}

fn is_sequence_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn strip_comment(text: &str) -> &str {
    let mut previous_space = true;
    for (index, ch) in text.char_indices() {
        if ch == '#' && previous_space {
            return text[..index].trim_end();
        }
        previous_space = ch == ' ';
    }
    text
}

fn is_float(text: &str) -> bool {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (unsigned, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((whole, fraction)) => {
            (digits(whole) && (fraction.is_empty() || digits(fraction)))
                || (whole.is_empty() && digits(fraction))
        }
        None => digits(mantissa),
    };
    let exponent_ok =
        exponent.is_none_or(|exp| digits(exp.strip_prefix(['-', '+']).unwrap_or(exp)));
    mantissa_ok && exponent_ok
}

fn resolve_plain(text: &str) -> Result<Value, SkillBundleError> {
    match text {
        "null" | "Null" | "NULL" | "~" => return Ok(Value::Null),
        "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
        _ => {}
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    if matches!(
        unsigned,
        ".inf" | ".Inf" | ".INF" | ".nan" | ".NaN" | ".NAN"
    ) {
        return Err(unsupported("infinity and NaN are not representable", text));
    }
    let out_of_range = || unsupported("number out of range", text);
    if let Some(hex) = text.strip_prefix("0x").filter(|h| !h.is_empty()) {
        if hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let value = u64::from_str_radix(hex, 16).map_err(|_| out_of_range())?;
            return Ok(Value::Number(value.into()));
        }
        return Ok(Value::String(text.to_string()));
    }
    if let Some(octal) = text.strip_prefix("0o").filter(|o| !o.is_empty()) {
        if octal.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            let value = u64::from_str_radix(octal, 8).map_err(|_| out_of_range())?;
            return Ok(Value::Number(value.into()));
        }
        return Ok(Value::String(text.to_string()));
    }
    if !unsigned.is_empty() && unsigned.bytes().all(|b| b.is_ascii_digit()) {
        let parsed = text
            .parse::<i64>()
            .map(Number::from)
            .or_else(|_| {
                text.trim_start_matches('+')
                    .parse::<u64>()
                    .map(Number::from)
            })
            .map_err(|_| out_of_range())?;
        return Ok(Value::Number(parsed));
    }
    if is_float(text) {
        let value = text.parse::<f64>().map_err(|_| out_of_range())?;
        return Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(out_of_range);
    }
    Ok(Value::String(text.to_string()))
}

fn checked_string(text: String) -> Result<Value, SkillBundleError> {
    reject_line_separators(&text)?;
    if contains_forbidden_unicode(&text) {
        return Err(invalid("Scalar contains control or invisible characters"));
    }
    Ok(Value::String(text))
}

fn flow_item(item: &str, whole: &str) -> Result<Value, SkillBundleError> {
    let first = item.chars().next();
    let structural = item.starts_with("- ") || item.contains(": ") || item.ends_with(':');
    if first.is_none_or(|ch| INDICATOR_STARTS.contains(&ch))
        || item.contains(['[', ']', '{', '}', '"', '\''])
        || structural
    {
        return Err(unsupported(
            "empty entry, nesting, quotes or indicator in a flow sequence",
            whole,
        ));
    }
    match resolve_plain(item)? {
        Value::String(text) => checked_string(text),
        other => Ok(other),
    }
}

fn parse_flow(text: &str) -> Result<Option<Value>, SkillBundleError> {
    if text == "{}" {
        return Ok(Some(Value::Object(Map::new())));
    }
    let Some(inner) = text.strip_prefix('[') else {
        return Ok(None);
    };
    let inner = inner
        .strip_suffix(']')
        .ok_or_else(|| unsupported("unterminated flow sequence", text))?;
    if inner.trim().is_empty() {
        return Ok(Some(Value::Array(Vec::new())));
    }
    let items = inner
        .split(',')
        .map(|item| flow_item(item.trim(), text))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(Value::Array(items)))
}

fn parse_scalar(rest: &str, flow: bool) -> Result<Value, SkillBundleError> {
    if flow && let Some(value) = parse_flow(strip_comment(rest))? {
        return Ok(value);
    }
    if let Some((decoded, tail)) = scan_quoted(rest)? {
        let comment_follows = tail.starts_with(' ') && tail.trim_start().starts_with('#');
        if !tail.is_empty() && !comment_follows {
            return Err(invalid(format!(
                "Unexpected text after quoted scalar: {rest}"
            )));
        }
        return checked_string(decoded);
    }
    let first = rest.chars().next().unwrap_or(' ');
    if INDICATOR_STARTS.contains(&first) {
        let what = match first {
            '[' | '{' | ']' | '}' | ',' => "flow collection",
            '|' | '>' => "block scalar",
            '&' | '*' => "anchor or alias",
            '!' => "tag",
            _ => "reserved indicator",
        };
        return Err(unsupported(what, rest));
    }
    let plain = strip_comment(rest);
    let starts_structural =
        ["- ", "? ", ": "].iter().any(|p| plain.starts_with(p)) || matches!(plain, "-" | "?" | ":");
    if starts_structural {
        return Err(unsupported(
            "indicator at the start of a plain scalar",
            rest,
        ));
    }
    if plain.contains(": ") || plain.ends_with(':') {
        return Err(unsupported("': ' inside a plain scalar", rest));
    }
    resolve_plain(plain)
}

fn is_plain_core_string(text: &str) -> bool {
    if matches!(
        text,
        "null" | "Null" | "NULL" | "~" | "true" | "True" | "TRUE" | "false" | "False" | "FALSE"
    ) {
        return false;
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    if matches!(
        unsigned,
        ".inf" | ".Inf" | ".INF" | ".nan" | ".NaN" | ".NAN"
    ) {
        return false;
    }
    if let Some(hex) = text.strip_prefix("0x").filter(|h| !h.is_empty())
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return false;
    }
    if let Some(octal) = text.strip_prefix("0o").filter(|o| !o.is_empty())
        && octal.bytes().all(|b| (b'0'..=b'7').contains(&b))
    {
        return false;
    }
    if !unsigned.is_empty() && unsigned.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    !is_float(text)
}

fn split_key(text: &str) -> Result<Option<(String, &str)>, SkillBundleError> {
    if let Some((key, tail)) = scan_quoted(text)? {
        let Some(rest) = tail.strip_prefix(':') else {
            return Ok(None);
        };
        if !(rest.is_empty() || rest.starts_with(' ')) {
            return Ok(None);
        }
        return Ok(Some((checked_key(key)?, rest.trim_start())));
    }
    let end = match text.find(": ") {
        Some(index) => index,
        None if text.ends_with(':') => text.len() - 1,
        None => return Ok(None),
    };
    let key = &text[..end];
    let well_formed = key
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
    if !well_formed {
        return Err(unsupported("complex or non-simple key", text));
    }
    if !is_plain_core_string(key) {
        return Err(unsupported(
            "key that is not a string under the YAML core schema",
            key,
        ));
    }
    Ok(Some((key.to_string(), text[end + 1..].trim_start())))
}

fn checked_key(key: String) -> Result<String, SkillBundleError> {
    reject_line_separators(&key)?;
    if key.is_empty() || contains_forbidden_unicode(&key) {
        return Err(invalid("Empty key or key with control characters"));
    }
    Ok(key)
}

struct Parser<'a> {
    lines: Vec<Line<'a>>,
    pos: usize,
    flow: bool,
}

impl<'a> Parser<'a> {
    fn parse_node(&mut self, depth: usize) -> Result<Value, SkillBundleError> {
        if depth > MAX_DEPTH {
            return Err(invalid("Frontmatter nesting is too deep"));
        }
        if is_sequence_item(self.lines[self.pos].text) {
            self.parse_sequence(depth)
        } else {
            self.parse_mapping(depth)
        }
    }

    fn nested_or_null(
        &mut self,
        parent_indent: usize,
        allow_same_indent_sequence: bool,
        depth: usize,
    ) -> Result<Value, SkillBundleError> {
        let Some(next) = self.lines.get(self.pos) else {
            return Ok(Value::Null);
        };
        if next.indent > parent_indent {
            return self.parse_node(depth + 1);
        }
        if allow_same_indent_sequence && next.indent == parent_indent && is_sequence_item(next.text)
        {
            return self.parse_sequence(depth + 1);
        }
        Ok(Value::Null)
    }

    fn inline_value(
        &mut self,
        rest: &str,
        parent_indent: usize,
        allow_same_indent_sequence: bool,
        depth: usize,
    ) -> Result<Value, SkillBundleError> {
        if rest.is_empty() || rest.starts_with('#') {
            return self.nested_or_null(parent_indent, allow_same_indent_sequence, depth);
        }
        let value = parse_scalar(rest, self.flow)?;
        if self
            .lines
            .get(self.pos)
            .is_some_and(|n| n.indent > parent_indent)
        {
            return Err(unsupported("multi-line scalar or unexpected nesting", rest));
        }
        Ok(value)
    }

    fn parse_mapping(&mut self, depth: usize) -> Result<Value, SkillBundleError> {
        let indent = self.lines[self.pos].indent;
        let mut map = Map::new();
        while let Some(line) = self.lines.get(self.pos) {
            if line.indent != indent {
                break;
            }
            if is_sequence_item(line.text) {
                return Err(invalid(format!(
                    "Sequence item inside a mapping: {}",
                    line.text
                )));
            }
            let text = line.text;
            let (key, rest) = split_key(text)?
                .ok_or_else(|| invalid(format!("Expected 'key: value', got: {text}")))?;
            if map.contains_key(&key) {
                return Err(invalid(format!("Duplicate frontmatter key '{key}'")));
            }
            self.pos += 1;
            let value = self.inline_value(rest, indent, true, depth)?;
            map.insert(key, value);
        }
        self.expect_dedent(indent)?;
        Ok(Value::Object(map))
    }

    fn parse_sequence(&mut self, depth: usize) -> Result<Value, SkillBundleError> {
        let indent = self.lines[self.pos].indent;
        let mut items = Vec::new();
        while let Some(line) = self.lines.get(self.pos) {
            if line.indent != indent || !is_sequence_item(line.text) {
                break;
            }
            let after_dash = &line.text[1..];
            let rest = after_dash.trim_start_matches(' ');
            let inner_indent = indent + 1 + (after_dash.len() - rest.len());
            if rest.is_empty() || rest.starts_with('#') {
                self.pos += 1;
                items.push(self.nested_or_null(indent, false, depth)?);
                continue;
            }
            if is_sequence_item(rest) || split_key(rest)?.is_some() {
                self.lines[self.pos] = Line {
                    indent: inner_indent,
                    text: rest,
                };
                items.push(self.parse_node(depth + 1)?);
                continue;
            }
            self.pos += 1;
            items.push(self.inline_value(rest, indent, false, depth)?);
        }
        self.expect_dedent(indent)?;
        Ok(Value::Array(items))
    }

    fn expect_dedent(&self, indent: usize) -> Result<(), SkillBundleError> {
        match self.lines.get(self.pos) {
            Some(next) if next.indent > indent => Err(invalid(format!(
                "Inconsistent indentation near: {}",
                next.text
            ))),
            _ => Ok(()),
        }
    }
}

fn required_string(fields: &Map<String, Value>, key: &str) -> Result<String, SkillBundleError> {
    match fields.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(invalid(format!("Frontmatter '{key}' must be a string"))),
        None => Err(invalid(format!("Frontmatter requires '{key}'"))),
    }
}

/// Parses the YAML frontmatter of a `SKILL.md` in a strict YAML 1.2 core-schema subset.
///
/// Accepted: block mappings and block sequences by space indentation, single- and double-quoted
/// strings, plain scalars typed as null, bool, integer, float or string, and trailing `# comments`.
/// Rejected: flow collections, block scalars, anchors, aliases, tags, tabs, duplicate keys,
/// `: ` inside plain scalars, complex keys, document markers, infinity and NaN, U+2028 and U+2029,
/// any control or invisible character in the frontmatter, and any invisible character, bare `\r`
/// or control other than tab and `\r\n` in the body. Line endings may be `\n` or `\r\n`.
pub fn parse_skill_frontmatter(text: &str) -> Result<SkillFrontmatter, SkillBundleError> {
    let (block, body) = split_frontmatter(text)?;
    let hidden = |what: &str| {
        SkillBundleError::rejected(
            "invalid_skill_markdown",
            format!(
                "{SKILL_MD} {what} contains disallowed control or invisible unicode characters"
            ),
        )
    };
    if block.iter().any(|line| contains_forbidden_unicode(line)) {
        return Err(hidden("frontmatter"));
    }
    if contains_forbidden_body_unicode(body) {
        return Err(hidden("body"));
    }
    if block.iter().map(|line| line.len() + 1).sum::<usize>() > MAX_FRONTMATTER_BYTES {
        return Err(invalid(format!(
            "Frontmatter exceeds {MAX_FRONTMATTER_BYTES} bytes"
        )));
    }
    let lines = lex(block)?;
    if lines.is_empty() {
        return Err(invalid("Frontmatter is empty"));
    }
    if lines[0].indent != 0 {
        return Err(invalid("Frontmatter must not be indented"));
    }
    let mut parser = Parser {
        lines,
        pos: 0,
        flow: false,
    };
    let fields = match parser.parse_node(0)? {
        Value::Object(map) => map,
        _ => return Err(invalid("Frontmatter must be a mapping")),
    };
    if parser.pos != parser.lines.len() {
        return Err(invalid(
            "Frontmatter has trailing content at inconsistent indentation",
        ));
    }
    let name = required_string(&fields, "name")?;
    validate_skill_name(&name)?;
    let description = required_string(&fields, "description")?;
    if description.trim().is_empty() || description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkillBundleError::rejected(
            "invalid_skill_description",
            format!("Frontmatter description must be 1..={MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    Ok(SkillFrontmatter {
        name,
        description,
        fields,
    })
}

fn manifest_error(err: SkillBundleError) -> SkillBundleError {
    match err {
        SkillBundleError::Rejected { message, .. } => {
            SkillBundleError::rejected("invalid_manifest", message)
        }
        other => other,
    }
}

/// Parses a skill's `manifest.yaml` with the same strict YAML subset as the frontmatter, plus `{}` and single-line flow sequences of plain scalars such as `[doc, general]`.
pub fn parse_manifest_mapping(text: &str) -> Result<Map<String, Value>, SkillBundleError> {
    let invalid_manifest = |message: &str| SkillBundleError::rejected("invalid_manifest", message);
    if text.len() > MAX_FRONTMATTER_BYTES {
        return Err(invalid_manifest(&format!(
            "manifest.yaml exceeds {MAX_FRONTMATTER_BYTES} bytes"
        )));
    }
    let bytes = text.as_bytes();
    let has_forbidden = if text.is_ascii() {
        bytes.iter().enumerate().any(|(idx, &b)| {
            (b < 0x20 && b != b'\n' && !(b == b'\r' && bytes.get(idx + 1) == Some(&b'\n')))
                || b == 0x7f
        })
    } else {
        text.lines().any(contains_forbidden_unicode)
    };
    if has_forbidden {
        return Err(invalid_manifest(
            "manifest.yaml contains disallowed control or invisible unicode characters",
        ));
    }
    let lines = lex(text.lines()).map_err(manifest_error)?;
    if lines.is_empty() || lines[0].indent != 0 {
        return Err(invalid_manifest(
            "manifest.yaml must be a non-empty, unindented mapping",
        ));
    }
    let mut parser = Parser {
        lines,
        pos: 0,
        flow: true,
    };
    let value = parser.parse_node(0).map_err(manifest_error)?;
    if parser.pos != parser.lines.len() {
        return Err(invalid_manifest(
            "manifest.yaml has trailing content at inconsistent indentation",
        ));
    }
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(invalid_manifest("manifest.yaml must be a mapping")),
    }
}
