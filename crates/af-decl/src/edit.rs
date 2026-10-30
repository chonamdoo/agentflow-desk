//! Byte-preserving edits of declaration files (design §32.x
//! `feat/1b-skill-apply`; skill-sources r1 §3.4 B M-4): `af skill apply` /
//! `remove` (and `af stack apply`, which shares the path) change one managed
//! entry at a time and keep every other byte — comments, blank lines, key
//! order, quoting, the other blocks — as it is.
//!
//! The edits are line-level and work on block-style mappings only: a name
//! added to or removed from the list at a mapping path (`attach.<comp>.
//! <node>`: one block item line, or one element of a single-line flow list;
//! a list that becomes empty takes its key line along, and so does a mapping
//! that becomes empty) and an item added to or removed from a top-level block
//! sequence (`skills[]` matched by its `name`, `stacks[]` by its `id`: set in
//! place as one flow-mapping line, or appended; removed with its lines), and
//! a top-level sugar scalar rewritten as the one-item sequence it stands for
//! (`profile: <p>` → `stacks:` + `- {id: default, profile: <p>, root: .}`).
//! Anything else is refused —
//! CRLF, a tab in an indentation, a flow mapping on the path (only an empty
//! `{}` is rewritten as a block), a flow list over several lines, a line
//! structure this module cannot find — and so is every edit whose result,
//! loaded again by the strict loader, is not exactly the intended document
//! (the last safety net: no structure is ever edited into another meaning).

use serde_json::{Map, Value as J};

use crate::yaml;

/// Why a file cannot be edited safely (the caller names the file).
pub type EditError = String;

type Res<T> = Result<T, EditError>;

fn doc(text: &str) -> Res<J> {
    yaml::load(text.as_bytes(), "edit", 0)
        .map(|n| n.to_json())
        .map_err(|e| format!("does not load ({e})"))
}

fn precheck(text: &str) -> Res<()> {
    if text.contains('\r') {
        return Err("CRLF line ends".into());
    }
    for (i, line) in text.split('\n').enumerate() {
        let lead: &str = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        if lead.contains('\t') {
            return Err(format!("a tab in the indentation of line {}", i + 1));
        }
        if line == "..." || (line == "---" && i > 0) {
            return Err(format!("a document marker on line {}", i + 1));
        }
    }
    Ok(())
}

/// The new text when it loads to `expected`, else why not.
fn verified(text: String, expected: &J) -> Res<String> {
    match doc(&text) {
        Ok(got) if got == *expected => Ok(text),
        Ok(_) => Err("the edited file would not mean the intended declaration".into()),
        Err(e) => Err(format!("the edited file {e}")),
    }
}

// --- lines ------------------------------------------------------------------------------------

struct Lines {
    lines: Vec<String>,
    /// Whether the text ended with a newline.
    newline: bool,
}

impl Lines {
    fn new(text: &str) -> Lines {
        let newline = text.ends_with('\n') || text.is_empty();
        let body = text.strip_suffix('\n').unwrap_or(text);
        let lines = if text.is_empty() {
            Vec::new()
        } else {
            body.split('\n').map(str::to_owned).collect()
        };
        Lines { lines, newline }
    }

    fn text(&self) -> String {
        let mut out = self.lines.join("\n");
        if !self.lines.is_empty() && self.newline {
            out.push('\n');
        }
        out
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// Whether `line` holds content (not blank, not a comment).
fn content(line: &str) -> bool {
    !blank(line) && !comment(line)
}

/// The index of the `#` that starts a trailing comment, outside quotes.
fn comment_at(s: &str) -> Option<usize> {
    let (mut single, mut double) = (false, false);
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'\\' if double => i += 1,
            b'#' if !single && !double && (i == 0 || bytes[i - 1] == b' ') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn unquote(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        serde_json::from_str::<String>(&format!("\"{inner}\"")).ok()
    } else if let Some(inner) = s.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        Some(inner.replace("''", "'"))
    } else if s.is_empty() {
        None
    } else {
        Some(s.to_owned())
    }
}

/// `(key, value text without its comment, comment text)` of a mapping line
/// at exactly `at` spaces.
fn key_line(line: &str, at: usize) -> Option<(String, String, String)> {
    if indent(line) != at || !content(line) {
        return None;
    }
    let rest = &line[at..];
    if rest.starts_with("- ") || rest == "-" {
        return None;
    }
    let (key, after) = if rest.starts_with('"') || rest.starts_with('\'') {
        let quote = rest.as_bytes()[0];
        let end = rest[1..].find(quote as char)? + 1;
        (unquote(&rest[..=end])?, &rest[end + 1..])
    } else {
        let colon = rest
            .find(": ")
            .or_else(|| rest.strip_suffix(':').map(|r| r.len()))?;
        (rest[..colon].trim_end().to_owned(), &rest[colon..])
    };
    let after = after.strip_prefix(':')?;
    if !(after.is_empty() || after.starts_with(' ')) {
        return None;
    }
    let (value, note) = match comment_at(after) {
        Some(i) => (after[..i].trim().to_owned(), after[i..].to_owned()),
        None => (after.trim().to_owned(), String::new()),
    };
    Some((key, value, note))
}

/// The end (exclusive) of the block of the line at `at` with indent `ind`:
/// the first later content line indented `ind` or less.
fn span_end(l: &Lines, at: usize, ind: usize, limit: usize) -> usize {
    (at + 1..limit)
        .find(|&i| content(&l.lines[i]) && indent(&l.lines[i]) <= ind)
        .unwrap_or(limit)
}

/// The last line of the block `(from, to)` that belongs to it: content or a
/// comment indented deeper than `ind` (trailing blank lines and outdented
/// comments stay with what follows).
fn last_inner(l: &Lines, from: usize, to: usize, ind: Option<usize>) -> usize {
    (from..to)
        .rev()
        .find(|&i| {
            let line = &l.lines[i];
            content(line) || (comment(line) && ind.is_none_or(|n| indent(line) > n))
        })
        .unwrap_or(from.saturating_sub(1))
}

/// The indentation of the children of the block `(from, to)`.
fn child_indent(l: &Lines, from: usize, to: usize) -> Option<usize> {
    (from..to)
        .find(|&i| content(&l.lines[i]))
        .map(|i| indent(&l.lines[i]))
}

fn find_key(l: &Lines, from: usize, to: usize, at: usize, key: &str) -> Option<usize> {
    (from..to).find(|&i| key_line(&l.lines[i], at).is_some_and(|(k, _, _)| k == key))
}

/// Flow-list elements of `[a, b]` (single line), or why not.
fn flow_items(value: &str) -> Res<Vec<String>> {
    let inner = value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or("a flow list that does not close on its line")?;
    if inner.contains('[') || inner.contains('{') || inner.contains(']') {
        return Err("a nested flow collection".into());
    }
    let mut out = Vec::new();
    for part in inner.split(',') {
        let part = part.trim();
        if !part.is_empty() {
            out.push(part.to_owned());
        }
    }
    Ok(out)
}

/// A name as YAML text: plain when that reads back as the same string.
fn scalar(name: &str) -> String {
    // `.` (the checkout root of a stack) is a plain string scalar.
    let plain = name == "."
        || !name.is_empty()
            && name.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b'@')
            })
            && !name.starts_with(['-', '@', '.'])
            && !matches!(
                name.to_ascii_lowercase().as_str(),
                "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n"
            )
            && name.parse::<f64>().is_err()
            && !name.starts_with("0x")
            && !name.starts_with("0o");
    if plain {
        name.to_owned()
    } else {
        serde_json::to_string(name).expect("string")
    }
}

// --- the JSON side ------------------------------------------------------------------------------

fn json_push(doc: &mut J, path: &[&str], name: &str) -> Res<()> {
    let mut cur = doc;
    for key in &path[..path.len() - 1] {
        let map = cur.as_object_mut().ok_or("not a mapping")?;
        cur = map
            .entry((*key).to_owned())
            .or_insert_with(|| J::Object(Map::new()));
        if cur.is_null() {
            *cur = J::Object(Map::new());
        }
    }
    let map = cur.as_object_mut().ok_or("not a mapping")?;
    let leaf = map
        .entry(path[path.len() - 1].to_owned())
        .or_insert_with(|| J::Array(Vec::new()));
    leaf.as_array_mut().ok_or("not a list")?.push(J::from(name));
    Ok(())
}

fn json_remove(doc: &mut J, path: &[&str], name: &str) {
    fn go(cur: &mut J, path: &[&str], name: &str) {
        let Some(map) = cur.as_object_mut() else {
            return;
        };
        let Some(child) = map.get_mut(path[0]) else {
            return;
        };
        if path.len() == 1 {
            if let Some(list) = child.as_array_mut() {
                list.retain(|v| v != name);
            }
        } else {
            go(child, &path[1..], name);
        }
        let empty = match &map[path[0]] {
            J::Array(a) => a.is_empty(),
            J::Object(o) => o.is_empty(),
            _ => false,
        };
        if empty {
            map.remove(path[0]);
        }
    }
    go(doc, path, name);
}

// --- list at a mapping path ---------------------------------------------------------------------

/// Append `name` to the name list at the mapping `path` (created when
/// absent, at the end of its parent block).
pub fn list_push(text: &str, path: &[&str], name: &str) -> Res<String> {
    precheck(text)?;
    assert!(!path.is_empty(), "a path names at least the list");
    let mut expected = if text.trim().is_empty() {
        J::Object(Map::new())
    } else {
        doc(text)?
    };
    json_push(&mut expected, path, name)?;
    let mut l = Lines::new(text);
    let (mut from, mut to, mut parent): (usize, usize, Option<usize>) = (0, l.lines.len(), None);
    for (depth, key) in path.iter().enumerate() {
        let at = match parent {
            None => 0,
            Some(p) => child_indent(&l, from, to).unwrap_or(p + 2),
        };
        let Some(i) = find_key(&l, from, to, at, key) else {
            // Build the rest of the path after the parent block's content.
            let mut new = Vec::new();
            for (k, rest) in path[depth..].iter().enumerate() {
                let pad = " ".repeat(at + 2 * k);
                if depth + k == path.len() - 1 {
                    new.push(format!("{pad}{}: [{}]", scalar(rest), scalar(name)));
                } else {
                    new.push(format!("{pad}{}:", scalar(rest)));
                }
            }
            let pos = match parent {
                None => l.lines.len(),
                Some(p) => last_inner(&l, from, to, Some(p)) + 1,
            };
            if pos == l.lines.len() {
                l.newline = true;
            }
            l.lines.splice(pos..pos, new);
            return verified(l.text(), &expected);
        };
        let (_, value, note) = key_line(&l.lines[i], at).expect("found");
        let end = span_end(&l, i, at, to);
        if depth == path.len() - 1 {
            if value.starts_with('[') {
                let mut items = flow_items(&value)?;
                items.push(scalar(name));
                l.lines[i] = rebuild(
                    &l.lines[i],
                    at,
                    key,
                    &format!("[{}]", items.join(", ")),
                    &note,
                );
            } else if value.is_empty() {
                let item_at = child_indent(&l, i + 1, end).ok_or("a list key without items")?;
                let pos = last_inner(&l, i + 1, end, Some(at)) + 1;
                l.lines
                    .insert(pos, format!("{}- {}", " ".repeat(item_at), scalar(name)));
            } else {
                return Err(format!("{key} is not a list of names"));
            }
            return verified(l.text(), &expected);
        }
        if value == "{}" {
            l.lines[i] = rebuild(&l.lines[i], at, key, "", &note);
        } else if !value.is_empty() {
            return Err(format!("{key} is not a block mapping"));
        }
        (from, to, parent) = (i + 1, end, Some(at));
    }
    unreachable!("the loop returns at the leaf")
}

/// Remove `name` from the list at `path`; a list or mapping left empty goes
/// with its key line. Absent = unchanged.
pub fn list_remove(text: &str, path: &[&str], name: &str) -> Res<String> {
    precheck(text)?;
    let mut expected = doc(text)?;
    json_remove(&mut expected, path, name);
    let mut l = Lines::new(text);
    // Walk down, remembering each level's (key line, block end, indent).
    let mut chain: Vec<(usize, usize, usize)> = Vec::new();
    let (mut from, mut to, mut parent): (usize, usize, Option<usize>) = (0, l.lines.len(), None);
    for key in path {
        let at = match parent {
            None => 0,
            Some(p) => match child_indent(&l, from, to) {
                Some(c) if c > p => c,
                _ => return verified(l.text(), &expected),
            },
        };
        let Some(i) = find_key(&l, from, to, at, key) else {
            return verified(l.text(), &expected);
        };
        let end = span_end(&l, i, at, to);
        chain.push((i, end, at));
        (from, to, parent) = (i + 1, end, Some(at));
    }
    let (i, end, at) = *chain.last().expect("a path");
    let leaf = path[path.len() - 1];
    let (_, value, note) = key_line(&l.lines[i], at).expect("found");
    let emptied = if value.starts_with('[') {
        let items: Vec<String> = flow_items(&value)?
            .into_iter()
            .filter(|e| unquote(e).as_deref() != Some(name))
            .collect();
        l.lines[i] = rebuild(
            &l.lines[i],
            at,
            leaf,
            &format!("[{}]", items.join(", ")),
            &note,
        );
        items.is_empty()
    } else if value.is_empty() {
        let item_at = child_indent(&l, i + 1, end).ok_or("a list key without items")?;
        let mut kept = 0;
        let mut drop = None;
        for k in i + 1..end {
            let line = &l.lines[k];
            if indent(line) == item_at && content(line) {
                let rest = line[item_at..]
                    .strip_prefix("- ")
                    .ok_or("a list item that is not `- name`")?;
                let item = match comment_at(rest) {
                    Some(c) => &rest[..c],
                    None => rest,
                };
                if unquote(item).as_deref() == Some(name) && drop.is_none() {
                    drop = Some(k);
                } else {
                    kept += 1;
                }
            } else if content(line) {
                return Err("a list item over several lines".into());
            }
        }
        if let Some(k) = drop {
            l.lines.remove(k);
        }
        kept == 0
    } else {
        return Err(format!("{leaf} is not a list of names"));
    };
    if emptied {
        // Remove the emptied key and every ancestor left without a child.
        let mut level = chain.len();
        while level > 0 {
            level -= 1;
            let (line, _, at) = chain[level];
            let end = span_end(&l, line, at, l.lines.len());
            let stop = last_inner(&l, line + 1, end, Some(at)) + 1;
            l.lines.drain(line..stop.max(line + 1));
            if level == 0 {
                break;
            }
            let (pline, _, pat) = chain[level - 1];
            let pend = span_end(&l, pline, pat, l.lines.len());
            if (pline + 1..pend).any(|k| content(&l.lines[k])) {
                break;
            }
        }
    }
    verified(l.text(), &expected)
}

fn rebuild(line: &str, at: usize, key: &str, value: &str, note: &str) -> String {
    // Keep the key exactly as written (quoting included).
    let rest = &line[at..];
    let key_text = if rest.starts_with('"') || rest.starts_with('\'') {
        let quote = rest.as_bytes()[0] as char;
        let end = rest[1..].find(quote).map_or(rest.len(), |e| e + 2);
        &rest[..end]
    } else {
        &rest[..rest.find(':').unwrap_or(key.len())]
    };
    let mut out = format!("{}{key_text}:", " ".repeat(at));
    if !value.is_empty() {
        out.push(' ');
        out.push_str(value);
    }
    if !note.is_empty() {
        // `note` is the line's trailing comment; keep the spacing before it.
        let hash = line.len() - note.len();
        let gap = (hash - line[..hash].trim_end_matches(' ').len()).max(1);
        out.push_str(&" ".repeat(gap));
        out.push_str(note);
    }
    out
}

// --- items of a top-level block sequence ------------------------------------------------------------

/// A one-line flow mapping `{k: v, …}` of string fields.
fn flow_mapping(fields: &[(&str, &str)]) -> String {
    let parts: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{k}: {}", scalar(v)))
        .collect();
    format!("{{{}}}", parts.join(", "))
}

/// A flow value: a string scalar, a boolean, or a one-line list of strings.
fn flow_value(v: &J) -> Res<String> {
    match v {
        J::String(s) => Ok(scalar(s)),
        J::Bool(b) => Ok(b.to_string()),
        J::Array(items) => {
            let parts = items
                .iter()
                .map(|i| {
                    i.as_str()
                        .map(scalar)
                        .ok_or_else(|| "a list item that is not a string".to_owned())
                })
                .collect::<Res<Vec<String>>>()?;
            Ok(format!("[{}]", parts.join(", ")))
        }
        _ => Err("a value that is not a string, a boolean or a list of strings".into()),
    }
}

/// A one-line flow mapping of `item` (its keys in order).
fn flow_item(item: &[(&str, J)]) -> Res<String> {
    let parts = item
        .iter()
        .map(|(k, v)| Ok(format!("{}: {}", scalar(k), flow_value(v)?)))
        .collect::<Res<Vec<String>>>()?;
    Ok(format!("{{{}}}", parts.join(", ")))
}

fn item_json(item: &[(&str, J)]) -> J {
    J::Object(
        item.iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    )
}

/// The lines `[start, stop)` of item `index` of the block sequence whose key
/// line is `i` (block end `end`), and the items' indentation.
fn item_span(l: &Lines, i: usize, end: usize, index: usize) -> Res<(usize, usize, usize)> {
    let items: Vec<usize> = (i + 1..end)
        .filter(|&k| content(&l.lines[k]) && l.lines[k].trim_start().starts_with("- "))
        .collect();
    let item_at = items
        .first()
        .map(|&k| indent(&l.lines[k]))
        .ok_or("no items")?;
    let items: Vec<usize> = items
        .into_iter()
        .filter(|&k| indent(&l.lines[k]) == item_at)
        .collect();
    let start = *items
        .get(index)
        .ok_or("the items do not match the document")?;
    let mut stop = start + 1;
    while stop < end && !blank(&l.lines[stop]) && indent(&l.lines[stop]) > item_at {
        stop += 1;
    }
    Ok((start, stop, item_at))
}

/// Set the item of the top-level block sequence `key` whose `field` is
/// `value` to `item` — in place, as one flow-mapping line (the item's other
/// lines go) — or append it when there is none (design §32.x
/// `feat/1b-stack-apply`: the order `start` applies staging in).
pub fn seq_set(text: &str, key: &str, field: &str, value: &str, item: &[(&str, J)]) -> Res<String> {
    precheck(text)?;
    let mut expected = if text.trim().is_empty() {
        J::Object(Map::new())
    } else {
        doc(text)?
    };
    let new = item_json(item);
    let list = expected
        .as_object_mut()
        .ok_or("not a mapping")?
        .entry(key.to_owned())
        .or_insert_with(|| J::Array(Vec::new()));
    if list.is_null() {
        return Err(format!("{key} is not a block list"));
    }
    let list = list
        .as_array_mut()
        .ok_or_else(|| format!("{key} is not a list"))?;
    let index = list.iter().position(|it| it[field] == value);
    match index {
        Some(n) => list[n] = new,
        None => list.push(new),
    }
    let line = flow_item(item)?;
    let mut l = Lines::new(text);
    match (find_key(&l, 0, l.lines.len(), 0, key), index) {
        (None, _) => {
            l.newline = true;
            l.lines.push(format!("{key}:"));
            l.lines.push(format!("  - {line}"));
        }
        (Some(i), Some(n)) => {
            let (_, v, _) = key_line(&l.lines[i], 0).expect("found");
            if !v.is_empty() {
                return Err(format!("{key} is not a block list"));
            }
            let end = span_end(&l, i, 0, l.lines.len());
            let (start, stop, item_at) = item_span(&l, i, end, n)?;
            l.lines
                .splice(start..stop, [format!("{}- {line}", " ".repeat(item_at))]);
        }
        (Some(i), None) => {
            let (_, v, note) = key_line(&l.lines[i], 0).expect("found");
            let end = span_end(&l, i, 0, l.lines.len());
            if v == "[]" {
                l.lines[i] = rebuild(&l.lines[i], 0, key, "", &note);
                l.lines.insert(i + 1, format!("  - {line}"));
            } else if v.is_empty() {
                let item_at = (i + 1..end)
                    .find(|&k| content(&l.lines[k]) && l.lines[k].trim_start().starts_with("- "))
                    .map_or(2, |k| indent(&l.lines[k]));
                let pos = last_inner(&l, i + 1, end, None).max(i) + 1;
                let pos = if pos > end { end } else { pos };
                l.lines
                    .insert(pos, format!("{}- {line}", " ".repeat(item_at)));
            } else {
                return Err(format!("{key} is not a block list"));
            }
        }
    }
    verified(l.text(), &expected)
}

/// Rewrite the top-level scalar `key` as the block sequence `seq_key` with
/// the one item `item` it stands for (the sugar `profile: <p>` →
/// `stacks: [{id: default, profile: <p>, root: .}]`); the line's trailing
/// comment stays on the `seq_key:` line.
pub fn sugar_to_seq(text: &str, key: &str, seq_key: &str, item: &[(&str, J)]) -> Res<String> {
    precheck(text)?;
    let mut expected = doc(text)?;
    let map = expected.as_object_mut().ok_or("not a mapping")?;
    if map.remove(key).is_none() {
        return Err(format!("{key} not found"));
    }
    if map.contains_key(seq_key) {
        return Err(format!("{seq_key} is already declared next to {key}"));
    }
    map.insert(seq_key.to_owned(), J::Array(vec![item_json(item)]));
    let mut l = Lines::new(text);
    let i = find_key(&l, 0, l.lines.len(), 0, key).ok_or_else(|| format!("{key} not found"))?;
    let (_, value, note) = key_line(&l.lines[i], 0).expect("found");
    if value.is_empty() || value.starts_with(['[', '{', '|', '>', '&', '*', '!']) {
        return Err(format!("{key} is not a one-line scalar"));
    }
    if (i + 1..span_end(&l, i, 0, l.lines.len())).any(|k| content(&l.lines[k])) {
        return Err(format!("{key} continues over several lines"));
    }
    let mut head = format!("{seq_key}:");
    if !note.is_empty() {
        let line = &l.lines[i];
        let hash = line.len() - note.len();
        let gap = (hash - line[..hash].trim_end_matches(' ').len()).max(1);
        head.push_str(&" ".repeat(gap));
        head.push_str(&note);
    }
    l.lines
        .splice(i..=i, [head, format!("  - {}", flow_item(item)?)]);
    verified(l.text(), &expected)
}

/// Append the item `fields` (a one-line flow mapping) to the top-level
/// block sequence `key` (created at the end of the file when absent).
pub fn seq_push(text: &str, key: &str, fields: &[(&str, &str)]) -> Res<String> {
    precheck(text)?;
    let mut expected = if text.trim().is_empty() {
        J::Object(Map::new())
    } else {
        doc(text)?
    };
    let item: Map<String, J> = fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), J::from(*v)))
        .collect();
    expected
        .as_object_mut()
        .ok_or("not a mapping")?
        .entry(key.to_owned())
        .or_insert_with(|| J::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("{key} is not a list"))?
        .push(J::Object(item));
    let mut l = Lines::new(text);
    let line = flow_mapping(fields);
    match find_key(&l, 0, l.lines.len(), 0, key) {
        None => {
            l.newline = true;
            l.lines.push(format!("{key}:"));
            l.lines.push(format!("  - {line}"));
        }
        Some(i) => {
            let (_, value, note) = key_line(&l.lines[i], 0).expect("found");
            let end = span_end(&l, i, 0, l.lines.len());
            if value == "[]" {
                l.lines[i] = rebuild(&l.lines[i], 0, key, "", &note);
                l.lines.insert(i + 1, format!("  - {line}"));
            } else if value.is_empty() {
                let item_at = (i + 1..end)
                    .find(|&k| content(&l.lines[k]) && l.lines[k].trim_start().starts_with("- "))
                    .map_or(2, |k| indent(&l.lines[k]));
                let pos = last_inner(&l, i + 1, end, None).max(i) + 1;
                let pos = if pos > end { end } else { pos };
                l.lines
                    .insert(pos, format!("{}- {line}", " ".repeat(item_at)));
            } else {
                return Err(format!("{key} is not a block list"));
            }
        }
    }
    verified(l.text(), &expected)
}

/// Whether removing one item emptied the sequence `key` (it left the document).
fn list_len_was_one(expected: &J, key: &str) -> bool {
    expected.get(key).is_none()
}

/// Remove the item whose `name` is `name` from the top-level block sequence
/// `key` (the sequence goes with its key when it empties). Absent = unchanged.
pub fn seq_remove(text: &str, key: &str, name: &str) -> Res<String> {
    seq_remove_by(text, key, "name", name)
}

/// [`seq_remove`] of the item whose `field` is `value`.
pub fn seq_remove_by(text: &str, key: &str, field: &str, value: &str) -> Res<String> {
    precheck(text)?;
    let mut expected = doc(text)?;
    let Some(list) = expected.get_mut(key).and_then(J::as_array_mut) else {
        return Ok(text.to_owned());
    };
    let Some(index) = list.iter().position(|item| item[field] == value) else {
        return Ok(text.to_owned());
    };
    list.remove(index);
    if list.is_empty() {
        expected.as_object_mut().expect("mapping").remove(key);
    }
    let mut l = Lines::new(text);
    let i = find_key(&l, 0, l.lines.len(), 0, key).ok_or_else(|| format!("{key} not found"))?;
    let (_, value, _) = key_line(&l.lines[i], 0).expect("found");
    if !value.is_empty() {
        return Err(format!("{key} is not a block list"));
    }
    let end = span_end(&l, i, 0, l.lines.len());
    let (start, stop, _) = item_span(&l, i, end, index)?;
    l.lines.drain(start..stop);
    if list_len_was_one(&expected, key) {
        let end = span_end(&l, i, 0, l.lines.len());
        let last = last_inner(&l, i + 1, end, Some(0)) + 1;
        l.lines.drain(i..last.max(i + 1));
    }
    verified(l.text(), &expected)
}

/// Split the inside of a one-line flow mapping at its top-level commas
/// (quotes respected), or why not.
fn flow_parts(inner: &str) -> Res<Vec<String>> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut single, mut double, mut escaped) = (false, false, false);
    for c in inner.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if double => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '{' | '}' | '[' | ']' if !single && !double => {
                return Err("a nested flow collection".into());
            }
            ',' if !single && !double => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if single || double {
        return Err("an unterminated quote".into());
    }
    out.push(cur);
    Ok(out
        .into_iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect())
}

/// Update the string `fields` of the existing item whose `by` field is
/// `value` in the top-level block sequence `key`, keeping its other fields
/// (unlike [`seq_set`], which replaces or appends a whole item; §32.x
/// `feat/1b-skill-sources`: a pin's
/// `commit`·`digest`, a source's `sha256`). A one-line flow mapping item is
/// rewritten on its line — its other fields, their order and quoting, and
/// its trailing comment kept; a block mapping item gets each field line's
/// value replaced (or a new line after its last). Any other shape refuses.
pub fn seq_update(
    text: &str,
    key: &str,
    by: &str,
    value: &str,
    fields: &[(&str, &str)],
) -> Res<String> {
    precheck(text)?;
    let mut expected = doc(text)?;
    let list = expected
        .get_mut(key)
        .and_then(J::as_array_mut)
        .ok_or_else(|| format!("{key} is not a list"))?;
    let index = list
        .iter()
        .position(|item| item[by] == value)
        .ok_or_else(|| format!("{key}: no item with {by} {value:?}"))?;
    let item = list[index]
        .as_object_mut()
        .ok_or_else(|| format!("{key}[{index}] is not a mapping"))?;
    for (k, v) in fields {
        item.insert((*k).to_owned(), J::from(*v));
    }
    let mut l = Lines::new(text);
    let i = find_key(&l, 0, l.lines.len(), 0, key).ok_or_else(|| format!("{key} not found"))?;
    let (_, head, _) = key_line(&l.lines[i], 0).expect("found");
    if !head.is_empty() {
        return Err(format!("{key} is not a block list"));
    }
    let end = span_end(&l, i, 0, l.lines.len());
    let items: Vec<usize> = (i + 1..end)
        .filter(|&k| content(&l.lines[k]) && l.lines[k].trim_start().starts_with("- "))
        .collect();
    let item_at = items
        .first()
        .map(|&k| indent(&l.lines[k]))
        .ok_or("no items")?;
    let items: Vec<usize> = items
        .into_iter()
        .filter(|&k| indent(&l.lines[k]) == item_at)
        .collect();
    let start = *items
        .get(index)
        .ok_or("the items do not match the document")?;
    let line = l.lines[start].clone();
    let rest = &line[item_at + 2..];
    let (body, note) = match comment_at(rest) {
        Some(c) => (rest[..c].trim_end(), &rest[c..]),
        None => (rest.trim_end(), ""),
    };
    if let Some(inner) = body.strip_prefix('{') {
        let inner = inner
            .strip_suffix('}')
            .ok_or("a flow mapping that does not close on its line")?;
        let mut parts = flow_parts(inner)?;
        for (k, v) in fields {
            let text = format!("{k}: {}", scalar(v));
            match parts.iter().position(|p| {
                p.split_once(':')
                    .is_some_and(|(pk, _)| unquote(pk).as_deref() == Some(*k))
            }) {
                Some(at) => parts[at] = text,
                None => parts.push(text),
            }
        }
        let gap = if note.is_empty() {
            String::new()
        } else {
            let hash = line.len() - note.len();
            " ".repeat((hash - line[..hash].trim_end_matches(' ').len()).max(1))
        };
        l.lines[start] = format!(
            "{}- {{{}}}{gap}{note}",
            " ".repeat(item_at),
            parts.join(", ")
        );
        return verified(l.text(), &expected);
    }
    // A block mapping item: `- k: v` then `k: v` lines at item_at + 2.
    let mut stop = start + 1;
    while stop < end && !blank(&l.lines[stop]) && indent(&l.lines[stop]) > item_at {
        stop += 1;
    }
    let inner_at = item_at + 2;
    for (k, v) in fields {
        let mut done = false;
        for row in start..stop {
            let probe = if row == start {
                format!("{}{}", " ".repeat(inner_at), &l.lines[row][inner_at..])
            } else {
                l.lines[row].clone()
            };
            if let Some((pk, pv, pnote)) = key_line(&probe, inner_at)
                && pk == *k
            {
                if pv.starts_with(['{', '[', '|', '>']) {
                    return Err(format!("{key}[{index}].{k} is not a plain scalar"));
                }
                let rebuilt = rebuild(&probe, inner_at, k, &scalar(v), &pnote);
                l.lines[row] = if row == start {
                    format!("{}- {}", " ".repeat(item_at), &rebuilt[inner_at..])
                } else {
                    rebuilt
                };
                done = true;
                break;
            }
        }
        if !done {
            let last = last_inner(&l, start, stop, Some(item_at));
            l.lines.insert(
                last + 1,
                format!("{}{k}: {}", " ".repeat(inner_at), scalar(v)),
            );
            stop += 1;
        }
    }
    verified(l.text(), &expected)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_pin_is_set_in_place_in_flow_and_block_items() {
        let text = "# t\nskills:\n  - {name: a, source: sec, path: p, commit: 'x', digest: y}  # pin\n  - name: b\n    # keep\n    digest: old\n  - {name: c, source: kit}\n";
        let out = seq_update(
            text,
            "skills",
            "name",
            "a",
            &[("commit", "c1"), ("digest", "d1")],
        )
        .unwrap();
        assert_eq!(
            out,
            "# t\nskills:\n  - {name: a, source: sec, path: p, commit: c1, digest: d1}  # pin\n  - name: b\n    # keep\n    digest: old\n  - {name: c, source: kit}\n"
        );
        let out = seq_update(
            &out,
            "skills",
            "name",
            "b",
            &[("digest", "new"), ("commit", "k")],
        )
        .unwrap();
        assert!(
            out.contains("  - name: b\n    # keep\n    digest: new\n    commit: k\n  - {name: c"),
            "{out}"
        );
        let src = "schema: 1\nskill_sources:\n  - {id: s, kind: tarball, url: \"https://e/x.tar.gz\", sha256: \"aa\"}\n";
        let out = seq_update(src, "skill_sources", "id", "s", &[("sha256", "bb")]).unwrap();
        assert_eq!(
            out,
            "schema: 1\nskill_sources:\n  - {id: s, kind: tarball, url: \"https://e/x.tar.gz\", sha256: bb}\n"
        );
        assert_eq!(
            seq_remove_by(&out, "skill_sources", "id", "s").unwrap(),
            "schema: 1\n"
        );
        assert!(seq_update(src, "skill_sources", "id", "nope", &[("sha256", "bb")]).is_err());
    }
    use super::*;

    const TEAM: &str = "# team pin\nschema: 1\nattach:\n  core-stage1@1:\n    work: [a]  # first\n    review:\n      - b   # rule\n\npolicy_envelope:\n  skills: {local_detach: allow}  # ok\n";

    #[test]
    fn a_flow_list_gets_one_more_element_and_keeps_its_comment() {
        let out = list_push(TEAM, &["attach", "core-stage1@1", "work"], "c").unwrap();
        assert_eq!(
            out,
            TEAM.replace("work: [a]  # first", "work: [a, c]  # first")
        );
    }

    #[test]
    fn a_block_list_gets_one_more_line() {
        let out = list_push(TEAM, &["attach", "core-stage1@1", "review"], "c").unwrap();
        assert_eq!(
            out,
            TEAM.replace("      - b   # rule\n", "      - b   # rule\n      - c\n")
        );
    }

    #[test]
    fn missing_keys_are_created_at_the_end_of_their_block() {
        let out = list_push(TEAM, &["attach", "other@2", "work"], "c").unwrap();
        assert_eq!(
            out,
            TEAM.replace(
                "      - b   # rule\n",
                "      - b   # rule\n  other@2:\n    work: [c]\n"
            )
        );
        let out = list_push(TEAM, &["detach", "core-stage1@1", "work"], "a").unwrap();
        assert_eq!(
            out,
            format!("{TEAM}detach:\n  core-stage1@1:\n    work: [a]\n")
        );
        let out = list_push("", &["attach", "x@1", "work"], "a").unwrap();
        assert_eq!(out, "attach:\n  x@1:\n    work: [a]\n");
        let out = list_push("schema: 1", &["attach", "x@1", "work"], "a").unwrap();
        assert_eq!(out, "schema: 1\nattach:\n  x@1:\n    work: [a]\n");
    }

    #[test]
    fn an_empty_flow_mapping_becomes_a_block() {
        let out = list_push(
            "schema: 1\nattach: {}  # none yet\n",
            &["attach", "x@1", "work"],
            "a",
        )
        .unwrap();
        assert_eq!(
            out,
            "schema: 1\nattach:  # none yet\n  x@1:\n    work: [a]\n"
        );
    }

    #[test]
    fn removal_takes_emptied_keys_along_and_keeps_the_rest() {
        let out = list_remove(TEAM, &["attach", "core-stage1@1", "review"], "b").unwrap();
        assert_eq!(out, TEAM.replace("    review:\n      - b   # rule\n", ""));
        let out = list_remove(TEAM, &["attach", "core-stage1@1", "work"], "a").unwrap();
        assert_eq!(out, TEAM.replace("    work: [a]  # first\n", ""));
        let one = "schema: 1\nattach:\n  x@1:\n    work: [a]\n# tail\n";
        assert_eq!(
            list_remove(one, &["attach", "x@1", "work"], "a").unwrap(),
            "schema: 1\n# tail\n"
        );
        assert_eq!(
            list_remove(TEAM, &["attach", "nope@1", "work"], "a").unwrap(),
            TEAM
        );
        let flow = "attach:\n  x@1:\n    work: [a, \"b\", c]\n";
        assert_eq!(
            list_remove(flow, &["attach", "x@1", "work"], "b").unwrap(),
            "attach:\n  x@1:\n    work: [a, c]\n"
        );
    }

    #[test]
    fn unsafe_structures_are_refused() {
        for (text, path) in [
            (
                "attach: {x@1: {work: [a]}}\n",
                &["attach", "x@1", "work"][..],
            ),
            (
                "attach:\n  x@1:\n    work: [a,\n      b]\n",
                &["attach", "x@1", "work"],
            ),
            (
                "attach:\r\n  x@1:\r\n    work: [a]\r\n",
                &["attach", "x@1", "work"],
            ),
            ("attach:\n  x@1:\n\twork: [a]\n", &["attach", "x@1", "work"]),
            ("attach:\n  x@1:\n    work: a\n", &["attach", "x@1", "work"]),
        ] {
            assert!(list_push(text, path, "z").is_err(), "{text:?}");
        }
    }

    #[test]
    fn sequence_items_are_added_and_removed_by_name() {
        let team = "skills:\n  - {name: a, source: repo, path: x/a}\n  # b is ours\n  - name: b\n    source: kit\nattach: {}\n";
        let out = seq_push(
            team,
            "skills",
            &[("name", "c"), ("source", "path"), ("path", "d/c")],
        )
        .unwrap();
        assert_eq!(
            out,
            team.replace(
                "    source: kit\n",
                "    source: kit\n  - {name: c, source: path, path: d/c}\n"
            )
        );
        let out = seq_remove(team, "skills", "b").unwrap();
        assert_eq!(
            out,
            "skills:\n  - {name: a, source: repo, path: x/a}\n  # b is ours\nattach: {}\n"
        );
        let out = seq_remove(&seq_remove(team, "skills", "b").unwrap(), "skills", "a").unwrap();
        assert_eq!(out, "attach: {}\n");
        let out = seq_push(
            "schema: 1\n",
            "skills",
            &[("name", "c"), ("source", "path"), ("path", "d/c")],
        )
        .unwrap();
        assert_eq!(
            out,
            "schema: 1\nskills:\n  - {name: c, source: path, path: d/c}\n"
        );
        assert_eq!(seq_remove(team, "skills", "zz").unwrap(), team);
    }

    #[test]
    fn names_that_read_as_other_types_are_quoted() {
        assert_eq!(scalar("123"), "\"123\"");
        assert_eq!(scalar("true"), "\"true\"");
        assert_eq!(scalar("house-rules"), "house-rules");
        let out = list_push("", &["attach", "x@1", "work"], "123").unwrap();
        assert_eq!(out, "attach:\n  x@1:\n    work: [\"123\"]\n");
    }

    fn stack(id: &str, root: &str) -> Vec<(&'static str, J)> {
        vec![
            ("id", J::from(id)),
            ("profile", J::from("python")),
            ("root", J::from(root)),
        ]
    }

    #[test]
    fn stack_items_are_set_in_place_appended_and_removed_by_id() {
        let team = "# pin\nschema: 1\nstacks:\n  # api\n  - id: api\n    profile: python\n    root: .\n  - {id: old, profile: python, root: x}  # bye\npolicy_envelope: {}\n";
        let mut api = stack("api", ".");
        api.push(("gates_always", J::Bool(true)));
        let out = seq_set(team, "stacks", "id", "api", &api).unwrap();
        assert_eq!(
            out,
            "# pin\nschema: 1\nstacks:\n  # api\n  - {id: api, profile: python, root: ., gates_always: true}\n  - {id: old, profile: python, root: x}  # bye\npolicy_envelope: {}\n"
        );
        let mut svc = stack("svc", "services/api");
        svc.push(("depends_on", J::from(vec!["api"])));
        let out = seq_set(&out, "stacks", "id", "svc", &svc).unwrap();
        assert!(out.contains("  - {id: old, profile: python, root: x}  # bye\n  - {id: svc, profile: python, root: services/api, depends_on: [api]}\npolicy_envelope"), "{out}");
        let out = seq_remove_by(&out, "stacks", "id", "old").unwrap();
        assert!(!out.contains("old"), "{out}");
        assert_eq!(
            seq_set("schema: 1\n", "stacks", "id", "a", &stack("a", ".")).unwrap(),
            "schema: 1\nstacks:\n  - {id: a, profile: python, root: .}\n"
        );
        // A flow sequence is not edited.
        assert!(
            seq_set(
                "stacks: [{id: a, profile: p, root: .}]\n",
                "stacks",
                "id",
                "b",
                &stack("b", "b")
            )
            .is_err()
        );
    }

    #[test]
    fn the_sugar_line_becomes_the_sequence_it_stands_for() {
        let out = sugar_to_seq(
            "schema: 1\nprofile: python  # all\nattach: {}\n",
            "profile",
            "stacks",
            &stack("default", "."),
        )
        .unwrap();
        assert_eq!(
            out,
            "schema: 1\nstacks:  # all\n  - {id: default, profile: python, root: .}\nattach: {}\n"
        );
        assert!(sugar_to_seq("schema: 1\n", "profile", "stacks", &stack("default", ".")).is_err());
    }
}
