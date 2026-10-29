//! The strict loader (#300; packaging r1 P14 — `yaml-rust2` events, every
//! rule here).
//!
//! One document, a tree of mappings, sequences and scalars with the line of
//! every node and key. Refused, with the file and line: invalid UTF-8, a
//! syntax error, an empty stream, a second document, an anchor or alias, a
//! tag, a duplicate key (`duplicate key 'k' (first at line n)`), and any key
//! that is not a string — a plain scalar that resolves to null, a boolean or
//! a number, a collection, or the merge key `<<` (`YAML mapping keys must be
//! strings; merges are unsupported`). Plain scalars resolve by the YAML 1.2
//! core schema; quoted and block scalars are strings.
//!
//! JSON declarations (staging) are checked as JSON first and then loaded the
//! same way, so their duplicate keys are refused with a line too.

use std::borrow::Cow;
use std::collections::HashMap;

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

use crate::error::DeclError;

pub const KEY_RULE: &str = "YAML mapping keys must be strings; merges are unsupported";
const ANCHORS: &str = "anchors and aliases are unsupported";
const TAGS: &str = "tags are unsupported";

/// Largest declaration file the loader reads (bytes).
pub const MAX_BYTES: usize = 1024 * 1024;
/// Deepest collection nesting the loader builds (declaration files need ~8).
pub const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Seq(Vec<Node>),
    Map(Vec<Entry>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub value: Value,
    /// 1-based line where the node starts.
    pub line: usize,
    /// Index of the source file this node came from (merges keep it).
    pub src: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    /// 1-based line of the key.
    pub line: usize,
    pub value: Node,
}

impl Node {
    pub fn entries(&self) -> Option<&[Entry]> {
        match &self.value {
            Value::Map(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Node> {
        self.entries()?
            .iter()
            .find(|e| e.key == key)
            .map(|e| &e.value)
    }

    pub fn as_str(&self) -> Option<&str> {
        match &self.value {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The node as plain JSON (numbers stay numbers; non-finite floats are
    /// refused by the loader).
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as J;
        match &self.value {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Int(i) => J::from(*i),
            Value::Float(f) => serde_json::Number::from_f64(*f).map_or(J::Null, J::Number),
            Value::Str(s) => J::String(s.clone()),
            Value::Seq(items) => J::Array(items.iter().map(Node::to_json).collect()),
            Value::Map(entries) => J::Object(
                entries
                    .iter()
                    .map(|e| (e.key.clone(), e.value.to_json()))
                    .collect(),
            ),
        }
    }
}

/// The value of an integer-looking plain scalar; `None` when out of range.
fn int_value(s: &str) -> Option<i64> {
    if let Some(oct) = s.strip_prefix("0o") {
        i64::from_str_radix(oct, 8).ok()
    } else if let Some(hex) = s.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<i64>().ok()
    }
}

fn looks_int(s: &str) -> bool {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        || s.strip_prefix("0o")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| (b'0'..=b'7').contains(&b)))
        || s.strip_prefix("0x")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn looks_float(s: &str) -> bool {
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    if matches!(body, ".inf" | ".Inf" | ".INF") || matches!(s, ".nan" | ".NaN" | ".NAN") {
        return true;
    }
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some((int, frac)) => {
            (!int.is_empty() || !frac.is_empty())
                && int.bytes().all(|b| b.is_ascii_digit())
                && frac.bytes().all(|b| b.is_ascii_digit())
        }
        None => !mantissa.is_empty() && mantissa.bytes().all(|b| b.is_ascii_digit()),
    };
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['-', '+']).unwrap_or(e);
        !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit())
    });
    mantissa_ok && exponent_ok && (mantissa.contains('.') || exponent.is_some())
}

enum Plain {
    Null,
    Bool(bool),
    Int(Option<i64>),
    Float,
    Str,
}

fn resolve(s: &str) -> Plain {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => Plain::Null,
        "true" | "True" | "TRUE" => Plain::Bool(true),
        "false" | "False" | "FALSE" => Plain::Bool(false),
        _ if looks_int(s) => Plain::Int(int_value(s)),
        _ if looks_float(s) => Plain::Float,
        _ => Plain::Str,
    }
}

enum Frame {
    Seq {
        line: usize,
        items: Vec<Node>,
    },
    Map {
        line: usize,
        entries: Vec<Entry>,
        key: Option<(String, usize)>,
        /// Key -> line of its first occurrence (duplicate check in O(1)).
        seen: HashMap<String, usize>,
    },
}

struct Builder<'a> {
    file: &'a str,
    lines: Vec<&'a str>,
    src: usize,
    stack: Vec<Frame>,
    root: Option<Node>,
}

impl Builder<'_> {
    fn err(&self, line: usize, message: &str) -> DeclError {
        DeclError::at(self.file, line, "", message)
    }

    /// Line used for a property error (anchor, tag) on a value: the key that
    /// owns it when there is one, otherwise the node itself.
    fn owner_line(&self, line: usize) -> usize {
        match self.stack.last() {
            Some(Frame::Map {
                key: Some((_, key_line)),
                ..
            }) => *key_line,
            _ => line,
        }
    }

    fn in_key_position(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Map { key: None, .. }))
    }

    fn properties(&self, anchor: usize, tagged: bool, line: usize) -> Result<(), DeclError> {
        if anchor != 0 {
            return Err(self.err(self.owner_line(line), ANCHORS));
        }
        if tagged {
            return Err(self.err(self.owner_line(line), TAGS));
        }
        Ok(())
    }

    /// The line of the indicator (`key:` or `-`) an empty plain scalar
    /// belongs to: the last line at or before `line`/`col` with content
    /// other than whitespace and comments (the parser marks empty scalars at
    /// the next token).
    fn empty_value_line(&self, line: usize, col: usize) -> usize {
        let mut at = line;
        while at >= 1 {
            let full = self.lines.get(at - 1).copied().unwrap_or("");
            let prefix: String = if at == line {
                full.chars().take(col).collect()
            } else {
                full.to_owned()
            };
            let trimmed = prefix.trim_start();
            let content = if trimmed.starts_with('#') {
                ""
            } else {
                match trimmed.find(" #").or_else(|| trimmed.find("\t#")) {
                    Some(i) => &trimmed[..i],
                    None => trimmed,
                }
            };
            // On the mark's own line, `- ` indicators before the mark belong
            // to the next node (the parser marks an empty item there).
            let own_indicators = at == line && content.chars().all(|c| c == '-' || c == ' ');
            if !content.trim().is_empty() && !own_indicators {
                return at;
            }
            at -= 1;
        }
        line
    }

    fn push(&mut self, node: Node) {
        match self.stack.last_mut() {
            None => self.root = Some(node),
            Some(Frame::Seq { items, .. }) => items.push(node),
            Some(Frame::Map { entries, key, .. }) => {
                let (name, line) = key.take().expect("a value follows its key");
                entries.push(Entry {
                    key: name,
                    line,
                    value: node,
                });
            }
        }
    }

    fn key(&mut self, text: String, style: TScalarStyle, line: usize) -> Result<(), DeclError> {
        if style == TScalarStyle::Plain && (text == "<<" || !matches!(resolve(&text), Plain::Str)) {
            return Err(self.err(line, KEY_RULE));
        }
        let Some(Frame::Map { key, seen, .. }) = self.stack.last_mut() else {
            unreachable!("key position is a mapping");
        };
        if let Some(first) = seen.get(&text) {
            let message = format!("duplicate key '{text}' (first at line {first})");
            return Err(DeclError::at(self.file, line, "", message));
        }
        seen.insert(text.clone(), line);
        *key = Some((text, line));
        Ok(())
    }

    fn scalar(
        &mut self,
        text: String,
        style: TScalarStyle,
        line: usize,
        col: usize,
    ) -> Result<(), DeclError> {
        if self.in_key_position() {
            return self.key(text, style, line);
        }
        let line = if style == TScalarStyle::Plain && text.is_empty() {
            self.empty_value_line(line, col)
        } else {
            line
        };
        let value = if style == TScalarStyle::Plain {
            match resolve(&text) {
                Plain::Null => Value::Null,
                Plain::Bool(b) => Value::Bool(b),
                Plain::Int(Some(i)) => Value::Int(i),
                Plain::Int(None) => return Err(self.err(line, "integer out of range")),
                Plain::Float => match text.parse::<f64>() {
                    Ok(f) if f.is_finite() => Value::Float(f),
                    _ => return Err(self.err(line, "non-finite numbers are unsupported")),
                },
                Plain::Str => Value::Str(text),
            }
        } else {
            Value::Str(text)
        };
        self.push(Node {
            value,
            line,
            src: self.src,
        });
        Ok(())
    }
}

fn utf8(bytes: &[u8], file: &str) -> Result<String, DeclError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_owned()),
        Err(e) => {
            let line = 1 + bytes[..e.valid_up_to()]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            Err(DeclError::at(file, line, "", "not valid UTF-8"))
        }
    }
}

/// YAML 1.2 `c-printable` (tab, LF, CR, x20-x7E, x85, xA0-xD7FF,
/// xE000-xFFFD, x10000+). U+FEFF is refused except as the one leading BOM,
/// which [`decode`] strips.
fn printable(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{7e}' | '\u{85}' | '\u{a0}'..='\u{d7ff}'
        | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
        && c != '\u{feff}'
}

/// Bytes -> parser input: size bound, UTF-8, one leading BOM stripped, then
/// every character `c-printable` (yaml-rust2 ends the stream at NUL, so a
/// NUL would otherwise hide the rest of the file).
fn decode(bytes: &[u8], file: &str) -> Result<String, DeclError> {
    if bytes.len() > MAX_BYTES {
        return Err(DeclError::at(
            file,
            1,
            "",
            format_args!("file larger than {MAX_BYTES} bytes is unsupported"),
        ));
    }
    let text = utf8(bytes, file)?;
    let text = match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    };
    let mut line = 1;
    for c in text.chars() {
        if c == '\n' {
            line += 1;
        } else if !printable(c) {
            return Err(DeclError::at(
                file,
                line,
                "",
                format_args!("character U+{:04X} is not YAML c-printable", u32::from(c)),
            ));
        }
    }
    Ok(text)
}

/// Load one YAML document from `bytes`. `file` names the source in errors;
/// `src` is recorded on every node.
pub fn load(bytes: &[u8], file: &str, src: usize) -> Result<Node, DeclError> {
    let text = decode(bytes, file)?;
    let mut parser = Parser::new_from_str(&text);
    let mut b = Builder {
        lines: text.split('\n').collect(),
        file,
        src,
        stack: Vec::new(),
        root: None,
    };
    let mut documents = 0usize;
    loop {
        let (event, mark) = parser
            .next_token()
            .map_err(|e| DeclError::at(file, e.marker().line().max(1), "", e.info()))?;
        let line = mark.line().max(1);
        match event {
            Event::StreamStart | Event::DocumentEnd | Event::Nothing => {}
            Event::StreamEnd => break,
            Event::DocumentStart => {
                documents += 1;
                if documents > 1 {
                    return Err(b.err(line, "multiple YAML documents are unsupported"));
                }
            }
            Event::Alias(_) => return Err(b.err(b.owner_line(line), ANCHORS)),
            Event::Scalar(text, style, anchor, tag) => {
                b.properties(anchor, tag.is_some(), line)?;
                b.scalar(text, style, line, mark.col())?;
            }
            Event::SequenceStart(anchor, ref tag) | Event::MappingStart(anchor, ref tag) => {
                let is_map = matches!(event, Event::MappingStart(..));
                b.properties(anchor, tag.is_some(), line)?;
                if b.in_key_position() {
                    return Err(b.err(line, KEY_RULE));
                }
                if b.stack.len() >= MAX_DEPTH {
                    let message = format!("nesting deeper than {MAX_DEPTH} levels is unsupported");
                    return Err(b.err(line, &message));
                }
                b.stack.push(if is_map {
                    Frame::Map {
                        line,
                        entries: Vec::new(),
                        key: None,
                        seen: HashMap::new(),
                    }
                } else {
                    Frame::Seq {
                        line,
                        items: Vec::new(),
                    }
                });
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let node = match b.stack.pop().expect("balanced events") {
                    Frame::Seq { line, items } => Node {
                        value: Value::Seq(items),
                        line,
                        src,
                    },
                    Frame::Map { line, entries, .. } => Node {
                        value: Value::Map(entries),
                        line,
                        src,
                    },
                };
                b.push(node);
            }
        }
    }
    b.root
        .ok_or_else(|| DeclError::at(file, 1, "", "empty document (no YAML content)"))
}

/// Load a JSON declaration: valid JSON first, then the strict loader (which
/// refuses its duplicate keys with a line).
pub fn load_json(bytes: &[u8], file: &str, src: usize) -> Result<Node, DeclError> {
    let text = decode(bytes, file)?;
    if let Err(e) = serde_json::from_str::<serde_json::Value>(&text) {
        return Err(DeclError::at(
            file,
            e.line().max(1),
            "",
            format!("invalid JSON: {e}"),
        ));
    }
    load(join_surrogate_pairs(&text).as_bytes(), file, src)
}

/// JSON writes a character outside the BMP as a `\uD8xx\uDCxx` surrogate
/// pair; YAML reads `\u` as one code point and refuses a surrogate, so each
/// pair becomes the YAML 32-bit escape `\UXXXXXXXX` of its character. The
/// text is valid JSON (checked first), so escapes occur only inside strings
/// and every surrogate escape is paired; everything else, line ends
/// included, is unchanged.
fn join_surrogate_pairs(text: &str) -> Cow<'_, str> {
    fn hex4(text: &str, at: usize) -> Option<u32> {
        let digits = text.get(at..at + 4)?;
        u32::from_str_radix(digits, 16).ok()
    }
    if !text.contains("\\u") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = 0;
    let mut at = 0;
    let bytes = text.as_bytes();
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        let high = (bytes.get(at + 1) == Some(&b'u'))
            .then(|| hex4(text, at + 2))
            .flatten();
        let low = (bytes.get(at + 6) == Some(&b'\\') && bytes.get(at + 7) == Some(&b'u'))
            .then(|| hex4(text, at + 8))
            .flatten();
        match (high, low) {
            (Some(h @ 0xD800..=0xDBFF), Some(l @ 0xDC00..=0xDFFF)) => {
                let c = 0x10000 + ((h - 0xD800) << 10) + (l - 0xDC00);
                out.push_str(&text[rest..at]);
                out.push_str(&format!("\\U{c:08X}"));
                at += 12;
                rest = at;
            }
            // Any other escape is two characters (`\uXXXX` keeps its digits
            // as ordinary text after them).
            _ => at += 2,
        }
    }
    out.push_str(&text[rest..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(text: &str) -> String {
        load(text.as_bytes(), "f.yaml", 0).unwrap_err().to_string()
    }

    #[test]
    fn empty_values_take_the_line_of_their_indicator() {
        let node = load(b"a:\n  -\n\n  - b\n  - ~\nc:\n\n# x\nd: 1\n", "f", 0).unwrap();
        let a = node.get("a").unwrap();
        let Value::Seq(items) = &a.value else {
            panic!("seq")
        };
        assert_eq!((items[0].line, items[1].line, items[2].line), (2, 4, 5));
        assert_eq!(node.get("c").unwrap().line, 6);
    }

    #[test]
    fn plain_scalars_resolve_by_the_core_schema() {
        let node = load(
            b"a: 1\nb: -2\nc: 1.5\nd: true\ne: ~\nf: '1'\ng: on\nh: 0x1f\ni: 1e3\nj: v1.2\n",
            "f",
            0,
        )
        .unwrap();
        let v = node.to_json();
        assert_eq!(v["a"], 1);
        assert_eq!(v["b"], -2);
        assert_eq!(v["c"], 1.5);
        assert_eq!(v["d"], true);
        assert!(v["e"].is_null());
        assert_eq!(v["f"], "1");
        assert_eq!(v["g"], "on");
        assert_eq!(v["h"], 31);
        assert_eq!(v["i"], 1000.0);
        assert_eq!(v["j"], "v1.2");
    }

    #[test]
    fn lines_are_one_based_and_point_at_the_key() {
        let node = load(b"\n# c\nx:\n  y: [1,\n     2]\n", "f", 0).unwrap();
        let x = &node.entries().unwrap()[0];
        assert_eq!((x.key.as_str(), x.line), ("x", 3));
        let y = &x.value.entries().unwrap()[0];
        assert_eq!(y.line, 4);
    }

    #[test]
    fn structural_refusals_name_the_line() {
        assert_eq!(
            err("a: 1\na: 2\n"),
            "f.yaml:2: duplicate key 'a' (first at line 1)"
        );
        assert_eq!(err("a:\n  <<: {b: 1}\n"), format!("f.yaml:2: {KEY_RULE}"));
        assert_eq!(err("1: x\n"), format!("f.yaml:1: {KEY_RULE}"));
        assert_eq!(err("a: &x 1\nb: *x\n"), format!("f.yaml:1: {ANCHORS}"));
        assert_eq!(err("- *x\n").split(':').next(), Some("f.yaml"));
        assert_eq!(err("a: !!str 1\n"), format!("f.yaml:1: {TAGS}"));
        assert_eq!(
            err("a: 1\n---\nb: 2\n"),
            "f.yaml:2: multiple YAML documents are unsupported"
        );
        assert_eq!(err(""), "f.yaml:1: empty document (no YAML content)");
        assert_eq!(
            err("a: .inf\n"),
            "f.yaml:1: non-finite numbers are unsupported"
        );
        assert_eq!(
            err("a: 99999999999999999999\n"),
            "f.yaml:1: integer out of range"
        );
    }

    #[test]
    fn json_is_checked_as_json_and_keeps_lines() {
        let node = load_json(b"{\"a\":1,\n\"b\":{\"c\":[1,2]}}\n", "s.json", 0).unwrap();
        assert_eq!(
            node.to_json(),
            serde_json::json!({"a": 1, "b": {"c": [1, 2]}})
        );
        assert_eq!(node.entries().unwrap()[1].line, 2);
        let dup = load_json(b"{\"a\":1,\n\"a\":2}", "s.json", 0).unwrap_err();
        assert_eq!(
            dup.to_string(),
            "s.json:2: duplicate key 'a' (first at line 1)"
        );
        assert!(load_json(b"{\"a\": [", "s.json", 0).is_err());
        assert!(load_json(b"a: 1\n", "s.json", 0).is_err());
    }

    #[test]
    fn json_surrogate_pair_escapes_load_as_their_character() {
        // fuzz decl_yaml (feat/1a-fuzz-kani): valid JSON with a non-BMP
        // character written as a `\uD83D\uDE80` pair (what `json.dumps`
        // emits by default) was refused by the YAML scanner as an invalid
        // escape. Lines and duplicate-key refusals stay as they were.
        let text = "{\"a\": \"go \\ud83d\\ude80\",\n\"b\": [\"\\\\ud83d\", \"\\u00e9\\/\"],\n\"\\uD83D\\uDE00\": 1}";
        let node = load_json(text.as_bytes(), "p.json", 0).unwrap();
        assert_eq!(
            node.to_json(),
            serde_json::json!({"a": "go \u{1F680}", "b": ["\\ud83d", "\u{e9}/"], "\u{1F600}": 1})
        );
        let lines: Vec<usize> = node.entries().unwrap().iter().map(|e| e.line).collect();
        assert_eq!(lines, [1, 2, 3]);
        let dup = load_json(
            b"{\"\\ud83d\\ude80\":1,\n\"\xf0\x9f\x9a\x80\":2}",
            "p.json",
            0,
        )
        .unwrap_err();
        assert_eq!(
            dup.to_string(),
            "p.json:2: duplicate key '\u{1F680}' (first at line 1)"
        );
        assert!(load_json(b"{\"a\": \"\\ud83d\"}", "p.json", 0).is_err());
    }
}
