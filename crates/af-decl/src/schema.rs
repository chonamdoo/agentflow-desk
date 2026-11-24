//! Closed-schema helpers over loaded nodes. Every mapping is checked against
//! its allowed keys (`unknown keys: a, b` — sorted, at the first unknown
//! key's line) and every value against its type or closed set; errors carry
//! the node's own file and line, so a merged tree still names the file the
//! offending line came from.

use crate::error::DeclError;
use crate::yaml::{Entry, Node, Value};

/// Source files by index (`Node::src`).
#[derive(Debug, Default, Clone)]
pub struct Cx {
    files: Vec<String>,
    warnings: std::cell::RefCell<Vec<String>>,
}

impl Cx {
    pub fn new() -> Cx {
        Cx::default()
    }

    /// Register a source file; the result is the `src` for its nodes.
    pub fn add(&mut self, file: impl Into<String>) -> usize {
        self.files.push(file.into());
        self.files.len() - 1
    }

    pub fn file(&self, src: usize) -> &str {
        &self.files[src]
    }

    pub fn warn(&self, message: impl Into<String>) {
        self.warnings.borrow_mut().push(message.into());
    }

    pub fn warnings(&self) -> Vec<String> {
        self.warnings.borrow().clone()
    }

    pub fn err(&self, node: &Node, path: &str, message: impl std::fmt::Display) -> DeclError {
        DeclError::at(self.file(node.src), node.line, path, message)
    }

    pub fn err_at(
        &self,
        src: usize,
        line: usize,
        path: &str,
        message: impl std::fmt::Display,
    ) -> DeclError {
        DeclError::at(self.file(src), line, path, message)
    }
}

pub type R<T> = Result<T, DeclError>;

pub fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

pub fn index(path: &str, i: usize) -> String {
    format!("{path}[{i}]")
}

/// A mapping whose keys were checked against an allow-list.
pub struct Obj<'a> {
    pub node: &'a Node,
    pub path: String,
    entries: &'a [Entry],
}

impl<'a> Obj<'a> {
    pub fn get(&self, key: &str) -> Option<&'a Node> {
        self.entry(key).map(|e| &e.value)
    }

    pub fn entry(&self, key: &str) -> Option<&'a Entry> {
        self.entries.iter().find(|e| e.key == key)
    }

    pub fn req(&self, cx: &Cx, key: &str) -> R<&'a Node> {
        self.get(key).ok_or_else(|| {
            cx.err(
                self.node,
                &self.path,
                format_args!("missing required key '{key}'"),
            )
        })
    }

    pub fn at(&self, key: &str) -> String {
        join(&self.path, key)
    }

    pub fn entries(&self) -> &'a [Entry] {
        self.entries
    }
}

pub fn mapping<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a [Entry]> {
    node.entries()
        .ok_or_else(|| cx.err(node, path, "expected a mapping"))
}

/// Check `node` is a mapping with only `allowed` keys.
pub fn obj<'a>(cx: &Cx, node: &'a Node, path: &str, allowed: &[&str]) -> R<Obj<'a>> {
    let entries = mapping(cx, node, path)?;
    let unknown: Vec<&Entry> = entries
        .iter()
        .filter(|e| !allowed.contains(&e.key.as_str()))
        .collect();
    if let Some(first) = unknown.first() {
        let mut keys: Vec<&str> = unknown.iter().map(|e| e.key.as_str()).collect();
        af_core::sort::ord(&mut keys);
        return Err(cx.err_at(
            node.src,
            first.line,
            path,
            format_args!("unknown keys: {}", keys.join(", ")),
        ));
    }
    Ok(Obj {
        node,
        path: path.to_owned(),
        entries,
    })
}

pub fn string<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a str> {
    node.as_str()
        .ok_or_else(|| cx.err(node, path, "expected a string"))
}

/// A non-empty string.
pub fn text<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a str> {
    let s = string(cx, node, path)?;
    if s.trim().is_empty() {
        return Err(cx.err(node, path, "must not be empty"));
    }
    Ok(s)
}

pub fn boolean(cx: &Cx, node: &Node, path: &str) -> R<bool> {
    match node.value {
        Value::Bool(b) => Ok(b),
        _ => Err(cx.err(node, path, "expected true or false")),
    }
}

pub fn uint(cx: &Cx, node: &Node, path: &str) -> R<u64> {
    match node.value {
        Value::Int(i) if i >= 0 => Ok(i.unsigned_abs()),
        _ => Err(cx.err(node, path, "expected a non-negative integer")),
    }
}

/// An integer in `min..=max` (the range of the type that will hold it).
pub fn int_range(cx: &Cx, node: &Node, path: &str, min: u64, max: u64) -> R<u64> {
    match node.value {
        Value::Int(i) if i >= 0 && (min..=max).contains(&i.unsigned_abs()) => Ok(i.unsigned_abs()),
        Value::Int(_) => Err(cx.err(node, path, format_args!("must be between {min} and {max}"))),
        _ => Err(cx.err(node, path, "expected an integer")),
    }
}

pub fn positive(cx: &Cx, node: &Node, path: &str) -> R<u64> {
    match uint(cx, node, path)? {
        0 => Err(cx.err(node, path, "must be greater than 0")),
        n => Ok(n),
    }
}

pub fn seq<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a [Node]> {
    match &node.value {
        Value::Seq(items) => Ok(items),
        _ => Err(cx.err(node, path, "expected a list")),
    }
}

/// A list of non-empty strings.
pub fn text_list<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<Vec<&'a str>> {
    seq(cx, node, path)?
        .iter()
        .enumerate()
        .map(|(i, item)| text(cx, item, &index(path, i)))
        .collect()
}

pub fn one_of<'a>(cx: &Cx, node: &'a Node, path: &str, allowed: &[&str]) -> R<&'a str> {
    match node.as_str() {
        Some(s) if allowed.contains(&s) => Ok(s),
        _ => Err(cx.err(
            node,
            path,
            format_args!("must be one of {}", allowed.join(", ")),
        )),
    }
}

pub fn is_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// An identifier `[a-z0-9-]{1,64}` (R14 name rule; stack ids).
pub fn name<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a str> {
    let s = string(cx, node, path)?;
    if !is_name(s) {
        return Err(cx.err(
            node,
            path,
            format_args!("'{s}' must match [a-z0-9-]{{1,64}}"),
        ));
    }
    Ok(s)
}

/// A normalized checkout-relative path: `.` or `a/b` with no empty, `.` or
/// `..` component, no leading `/`, no trailing `/`, no backslash or NUL.
pub fn is_rel_path(s: &str) -> bool {
    s == "."
        || (!s.is_empty()
            && !s.contains(['\\', '\0'])
            && s.split('/').all(|c| !matches!(c, "" | "." | "..")))
}

pub fn rel_path<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a str> {
    let s = string(cx, node, path)?;
    if !is_rel_path(s) {
        return Err(cx.err(
            node,
            path,
            format_args!("'{s}' must be a normalized relative path"),
        ));
    }
    Ok(s)
}

/// A relative glob (no leading `/`, no `..` component).
pub fn rel_glob<'a>(cx: &Cx, node: &'a Node, path: &str) -> R<&'a str> {
    let s = text(cx, node, path)?;
    if s.starts_with('/') || s.contains('\\') || s.split('/').any(|c| c == "..") {
        return Err(cx.err(
            node,
            path,
            format_args!("'{s}' must be a relative path or glob"),
        ));
    }
    Ok(s)
}

pub fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn hex<'a>(cx: &Cx, node: &'a Node, path: &str, len: usize) -> R<&'a str> {
    match node.as_str() {
        Some(s) if is_hex(s, len) => Ok(s),
        _ => Err(cx.err(
            node,
            path,
            format_args!("must be {len} lowercase hex characters"),
        )),
    }
}

/// `schema: 1` (required).
pub fn schema_one(cx: &Cx, o: &Obj<'_>) -> R<()> {
    let node = o.req(cx, "schema")?;
    match node.value {
        Value::Int(1) => Ok(()),
        Value::Int(n) => Err(cx.err(
            node,
            &o.at("schema"),
            format_args!("unsupported schema {n} (this kit reads 1)"),
        )),
        _ => Err(cx.err(node, &o.at("schema"), "expected an integer")),
    }
}

/// Reject a repeated value in a list of strings at the repeat's line.
pub fn unique<'a>(cx: &Cx, items: &'a [Node], path: &str, what: &str) -> R<Vec<&'a str>> {
    let mut seen: Vec<&str> = Vec::new();
    for item in items {
        let s = item.as_str().unwrap_or_default();
        if seen.contains(&s) {
            return Err(cx.err(item, path, format_args!("duplicate {what} '{s}'")));
        }
        seen.push(s);
    }
    Ok(seen)
}
