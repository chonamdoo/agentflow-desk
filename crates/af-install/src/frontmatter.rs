//! The one SKILL.md frontmatter parser (#166, packaging r1 G17).
//!
//! It reads the top-level `key: scalar` mapping between the leading `---`
//! line and the next `---` (or `...`) line, with the scalar shapes YAML
//! defines for it: plain (with ` #` comments and indented continuation
//! lines), single- and double-quoted, and literal `|` / folded `>` block
//! scalars with `-`/`+` chomping, explicit indentation and more-indented
//! lines. CRLF line ends read as LF. Nested values (mappings, sequences)
//! are kept as "not a scalar"; the scalar fields are exposed by `get`, and
//! a list — flow `[a, b]` or a block of `- a` lines — by `list`
//! (skill-sources §16.3: v1's `requires`, read for W-S8 only).

use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frontmatter {
    fields: BTreeMap<String, Option<String>>,
    /// The indented lines of each non-scalar field (comment stripped,
    /// trimmed, in order), so a block list can be read back by `list`.
    nested: BTreeMap<String, Vec<String>>,
}

impl Frontmatter {
    /// The scalar value of `key`; `None` when absent or not a scalar.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).and_then(|v| v.as_deref())
    }

    /// Every key, scalar or not, in sorted order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.fields.keys().map(String::as_str)
    }

    /// The list value of `key`: a flow sequence `[a, b]` (a plain scalar to
    /// this parser) or a block sequence of `- a` lines; each item a plain or
    /// quoted scalar, empty items dropped. `None` when absent or not a list
    /// (another scalar, a nested mapping, a multi-line item).
    pub fn list(&self, key: &str) -> Option<Vec<String>> {
        match self.fields.get(key)? {
            Some(scalar) => {
                let inner = scalar.trim().strip_prefix('[')?.strip_suffix(']')?;
                Some(
                    split_flow(inner)
                        .into_iter()
                        .map(list_item)
                        .filter(|item| !item.is_empty())
                        .collect(),
                )
            }
            None => {
                let mut items = Vec::new();
                for line in self.nested.get(key)? {
                    if line.is_empty() {
                        continue;
                    }
                    let rest = if line == "-" {
                        ""
                    } else {
                        line.strip_prefix("- ")?
                    };
                    let item = list_item(rest);
                    if !item.is_empty() {
                        items.push(item);
                    }
                }
                Some(items)
            }
        }
    }
}

/// The items of a flow sequence's inside: split at commas outside quotes.
fn split_flow(inner: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let (mut start, mut quote, mut prev) = (0, None, ' ');
    let mut chars = inner.char_indices();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' && q == '"' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None if (c == '\'' || c == '"') && is_token_start(prev) => quote = Some(c),
            None if c == ',' => {
                items.push(&inner[start..i]);
                start = i + 1;
            }
            None => {}
        }
        prev = c;
    }
    items.push(&inner[start..]);
    items
}

/// A quote opens a quoted scalar only at the start of a token.
fn is_token_start(prev: char) -> bool {
    matches!(prev, ' ' | '\t' | '[' | ',' | '{')
}

/// One list item: trimmed, one pair of matching quotes removed.
fn list_item(raw: &str) -> String {
    let item = raw.trim();
    for quote in ['\'', '"'] {
        if item.len() >= 2 && item.starts_with(quote) && item.ends_with(quote) {
            return item[1..item.len() - 1].to_owned();
        }
    }
    item.to_owned()
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn strip_comment(value: &str) -> &str {
    let (mut quote, mut prev) = (None, ' ');
    let mut chars = value.char_indices();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' && q == '"' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None if (c == '\'' || c == '"') && is_token_start(prev) => quote = Some(c),
            None if c == '#' && (i == 0 || prev == ' ' || prev == '\t') => return &value[..i],
            None => {}
        }
        prev = c;
    }
    value
}

fn single_quoted(raw: &str) -> Result<String, String> {
    let inner = raw
        .strip_prefix('\'')
        .and_then(|r| r.rfind('\'').map(|end| &r[..end]))
        .ok_or_else(|| "unterminated single-quoted scalar".to_owned())?;
    Ok(inner.replace("''", "'"))
}

fn double_quoted(raw: &str) -> Result<String, String> {
    let body = raw.strip_prefix('"').expect("caller checked the quote");
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(out),
            '\\' => {
                let escaped = chars.next().ok_or("dangling escape")?;
                match escaped {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '0' => out.push('\0'),
                    '"' | '\\' | '/' | ' ' => out.push(escaped),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        let code = u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u escape")?;
                        out.push(char::from_u32(code).ok_or("bad \\u escape")?);
                    }
                    other => return Err(format!("unsupported escape \\{other}")),
                }
            }
            other => out.push(other),
        }
    }
    Err("unterminated double-quoted scalar".to_owned())
}

/// Literal/folded block scalar from `lines` (the lines after the header).
/// Returns the value and how many lines it consumed.
fn block_scalar(header: &str, lines: &[&str]) -> Result<(String, usize), String> {
    let folded = header.starts_with('>');
    let mut chomp = 'c';
    let mut explicit: Option<usize> = None;
    for c in strip_comment(&header[1..]).trim_end().chars() {
        match c {
            '-' | '+' => chomp = c,
            '1'..='9' => explicit = Some(c as usize - '0' as usize),
            _ => return Err(format!("bad block scalar header {header:?}")),
        }
    }
    let indent = match explicit {
        Some(n) => n,
        None => lines
            .iter()
            .find(|l| !is_blank(l))
            .map_or(0, |l| indent_of(l)),
    };
    let mut content: Vec<&str> = Vec::new();
    for line in lines {
        if is_blank(line) {
            content.push("");
        } else if indent > 0 && indent_of(line) >= indent {
            content.push(&line[indent..]);
        } else {
            break;
        }
    }
    let consumed = content.len();
    let last = content.iter().rposition(|l| !l.is_empty());
    let (body, trailing_empty) = match last {
        Some(i) => (&content[..=i], content.len() - i - 1),
        None => (&content[..0], content.len()),
    };
    let mut text = String::new();
    if folded {
        let mut previous: Option<&str> = None;
        let mut empties = 0usize;
        for line in body {
            if line.is_empty() {
                empties += 1;
                continue;
            }
            match previous {
                None => text.push_str(&"\n".repeat(empties)),
                Some(prev) => {
                    let more = |l: &str| l.starts_with(' ') || l.starts_with('\t');
                    if more(prev) || more(line) {
                        text.push_str(&"\n".repeat(empties + 1));
                    } else if empties == 0 {
                        text.push(' ');
                    } else {
                        text.push_str(&"\n".repeat(empties));
                    }
                }
            }
            text.push_str(line);
            previous = Some(line);
            empties = 0;
        }
    } else {
        text = body.join("\n");
    }
    let has_body = last.is_some();
    match chomp {
        '-' => {}
        '+' => {
            if has_body {
                text.push('\n');
            }
            text.push_str(&"\n".repeat(trailing_empty));
        }
        _ => {
            if has_body {
                text.push('\n');
            }
        }
    }
    Ok((text, consumed))
}

/// The frontmatter of a SKILL.md; `Ok(None)` when there is none.
pub fn parse_frontmatter(text: &str) -> Result<Option<Frontmatter>, String> {
    let text = text.replace("\r\n", "\n");
    let mut lines = text.split('\n');
    if lines.next() != Some("---") {
        return Ok(None);
    }
    let rest: Vec<&str> = lines.collect();
    let end = rest
        .iter()
        .position(|l| *l == "---" || *l == "...")
        .ok_or_else(|| "frontmatter is not closed".to_owned())?;
    let lines = &rest[..end];
    let mut fields = BTreeMap::new();
    let mut blocks: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if is_blank(line) || line.trim_start().starts_with('#') {
            continue;
        }
        if indent_of(line) > 0 {
            return Err(format!("unexpected indented line {line:?}"));
        }
        let (key, value) = line
            .split_once(':')
            .ok_or_else(|| format!("not a `key: value` line: {line:?}"))?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(format!("unsupported key {key:?}"));
        }
        if !value.is_empty() && !value.starts_with(' ') {
            return Err(format!("missing space after `{key}:`"));
        }
        let value = value.trim_start();
        let scalar = if value.starts_with('|') || value.starts_with('>') {
            let (text, consumed) = block_scalar(value, &lines[i..])?;
            i += consumed;
            Some(text)
        } else if value.starts_with('\'') {
            Some(single_quoted(value.trim_end())?)
        } else if value.starts_with('"') {
            Some(double_quoted(value)?)
        } else {
            let first = strip_comment(value).trim();
            let mut parts: Vec<&str> = if first.is_empty() {
                Vec::new()
            } else {
                vec![first]
            };
            let nested = first.is_empty();
            // A block list may sit at the key's own indent (`- a` lines).
            while i < lines.len()
                && (is_blank(lines[i])
                    || indent_of(lines[i]) > 0
                    || (nested && (lines[i] == "-" || lines[i].starts_with("- "))))
            {
                if !is_blank(lines[i]) {
                    parts.push(strip_comment(lines[i]).trim());
                }
                i += 1;
            }
            if nested {
                // A nested mapping or sequence: not a scalar field (its
                // lines are kept for `Frontmatter::list`).
                blocks.insert(
                    key.to_owned(),
                    parts.iter().map(|p| (*p).to_owned()).collect(),
                );
                fields.insert(key.to_owned(), None);
                continue;
            }
            Some(parts.join(" "))
        };
        if fields.insert(key.to_owned(), scalar).is_some() {
            return Err(format!("duplicate key {key:?}"));
        }
    }
    Ok(Some(Frontmatter {
        fields,
        nested: blocks,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description(front: &str) -> Option<String> {
        parse_frontmatter(&format!("---\n{front}---\nbody\n"))
            .unwrap()
            .unwrap()
            .get("description")
            .map(str::to_owned)
    }

    #[test]
    fn block_scalars_follow_yaml_chomping_and_folding() {
        assert_eq!(description("description: |\n  a\n  b\n").unwrap(), "a\nb\n");
        assert_eq!(description("description: |-\n  a\n  b\n").unwrap(), "a\nb");
        assert_eq!(
            description("description: |+\n  a\n\nnext: 1\n").unwrap(),
            "a\n\n"
        );
        assert_eq!(
            description("description: >\n  a\n  b\n\n  c\n").unwrap(),
            "a b\nc\n"
        );
        assert_eq!(
            description("description: >\n  a\n    x\n  b\n").unwrap(),
            "a\n  x\nb\n"
        );
    }

    #[test]
    fn quoted_and_plain_scalars() {
        assert_eq!(description("description: 'it''s'\n").unwrap(), "it's");
        assert_eq!(
            description("description: \"a\\tb\\\"\"\n").unwrap(),
            "a\tb\""
        );
        assert_eq!(description("description: words # c\n").unwrap(), "words");
        assert_eq!(description("description: one\n  two\n").unwrap(), "one two");
    }

    #[test]
    fn missing_or_unclosed_frontmatter() {
        assert_eq!(parse_frontmatter("no front\n").unwrap(), None);
        assert!(parse_frontmatter("---\nname: x\n").is_err());
        assert!(parse_frontmatter("---\nname: a\nname: b\n---\n").is_err());
        let nested = parse_frontmatter("---\nmeta:\n  k: v\nname: n\n---\n")
            .unwrap()
            .unwrap();
        assert_eq!(nested.get("meta"), None);
        assert_eq!(nested.get("name"), Some("n"));
    }

    #[test]
    fn lists_read_in_flow_and_block_form() {
        let fm = parse_frontmatter(
            "---\nflow: [a, 'b' , \"c\"]\nblock:\n  - x\n  - y # note\nempty: []\nplain: words\nmeta:\n  k: v\n---\nbody\n",
        )
        .unwrap()
        .unwrap();
        fn strings(items: &[&str]) -> Option<Vec<String>> {
            Some(items.iter().map(|s| (*s).to_owned()).collect())
        }
        assert_eq!(fm.list("flow"), strings(&["a", "b", "c"]));
        assert_eq!(fm.list("block"), strings(&["x", "y"]));
        assert_eq!(fm.list("empty"), strings(&[]));
        assert_eq!(fm.list("plain"), None);
        assert_eq!(fm.list("meta"), None);
        assert_eq!(fm.list("absent"), None);
        // The scalar view of a list is unchanged.
        assert_eq!(fm.get("flow"), Some("[a, 'b' , \"c\"]"));
        assert_eq!(fm.get("block"), None);
    }

    fn strings(items: &[&str]) -> Option<Vec<String>> {
        Some(items.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn an_unindented_block_list_is_the_value_of_the_key_above() {
        let fm = parse_frontmatter("---\nrequires:\n- a\n- b # note\nname: n\n---\n")
            .unwrap()
            .unwrap();
        assert_eq!(fm.list("requires"), strings(&["a", "b"]));
        assert_eq!(fm.get("name"), Some("n"));
        // A dash line with no key above it stays an error.
        assert!(parse_frontmatter("---\n- a\n---\n").is_err());
        assert!(parse_frontmatter("---\nname: n\n- a\n---\n").is_err());
    }

    #[test]
    fn quotes_protect_commas_and_hashes_in_list_items() {
        let fm = parse_frontmatter(
            "---\ncomma: [\"a,b\", c, 'd,e']\nhash: [a, \"b # c\"]\nblock:\n  - \"x # y\"\n  - 'p,q'\n---\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(fm.list("comma"), strings(&["a,b", "c", "d,e"]));
        assert_eq!(fm.list("hash"), strings(&["a", "b # c"]));
        assert_eq!(fm.list("block"), strings(&["x # y", "p,q"]));
    }
}
