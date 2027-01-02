use std::borrow::Cow;
use std::collections::BTreeSet;
use std::time::Instant;

use super::{Limit, Parse, Result, document::MAX_OUTPUT};

fn valid(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn decode(mut raw: &str) -> Result<Cow<'_, str>> {
    if !raw.contains('&') {
        return Ok(Cow::Borrowed(raw));
    }
    let mut decoded = String::new();
    while let Some((plain, rest)) = raw.split_once('&') {
        decoded.push_str(plain);
        let (name, tail) = rest.split_once(';').ok_or(Parse)?;
        decoded.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let digits = name.strip_prefix('#').ok_or(Parse)?;
                let (digits, radix) = digits.strip_prefix('x').map_or((digits, 10), |s| (s, 16));
                if digits.starts_with('+') {
                    return Err(Parse);
                }
                let code = u32::from_str_radix(digits, radix).map_err(|_| Parse)?;
                char::from_u32(code).filter(|&c| valid(c)).ok_or(Parse)?
            }
        });
        raw = tail;
    }
    decoded.push_str(raw);
    Ok(Cow::Owned(decoded))
}

fn name<'a>(src: &mut &'a str) -> Result<&'a str> {
    let end = src
        .find(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.' | '-' | ':'))
        .unwrap_or(src.len());
    let (tag, tail) = src.split_at(end);
    if !tag.starts_with(|c: char| c.is_alphabetic() || c == '_')
        || tag.ends_with(':')
        || tag.matches(':').count() > 1
    {
        return Err(Parse);
    }
    *src = tail;
    Ok(tag)
}

fn attributes(src: &mut &str) -> Result<(bool, bool)> {
    let mut seen = BTreeSet::new();
    let mut shared = false;
    loop {
        let trimmed = src.trim_ascii_start();
        for (end, empty) in [("/>", true), (">", false)] {
            if let Some(rest) = trimmed.strip_prefix(end) {
                *src = rest;
                return Ok((empty, shared));
            }
        }
        if trimmed.len() == src.len() {
            return Err(Parse);
        }
        *src = trimmed;
        let attr = name(src)?;
        if !seen.insert(attr) {
            return Err(Parse);
        }
        if seen.len() > 256 {
            return Err(Limit);
        }
        let quoted = src
            .trim_ascii_start()
            .strip_prefix('=')
            .ok_or(Parse)?
            .trim_ascii_start();
        let quote = quoted
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))
            .ok_or(Parse)?;
        let (value, rest) = quoted[1..].split_once(quote).ok_or(Parse)?;
        if value.contains('<') {
            return Err(Parse);
        }
        let value = decode(value)?;
        if attr == "t" && value == "s" {
            shared = true;
        }
        *src = rest;
    }
}

fn append(target: &mut String, text: &str) -> Result<()> {
    if target.len() + text.len() > MAX_OUTPUT {
        return Err(Limit);
    }
    target.push_str(text);
    Ok(())
}

#[derive(Default)]
pub(super) struct Text {
    body: String,
    strings: Vec<String>,
    nodes: usize,
}

#[derive(Default)]
struct Cell {
    value: String,
    shared: bool,
}

impl Text {
    fn end(&mut self, root: &str, tag: &str, cell: &mut Cell) -> Result<()> {
        match (root, tag) {
            ("sst", "si") => self.strings.push(std::mem::take(&mut cell.value)),
            ("worksheet", "c") => {
                let value = if cell.shared && !cell.value.is_empty() {
                    if cell.value.len() > 8 || !cell.value.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(Parse);
                    }
                    let i = cell.value.parse::<usize>().map_err(|_| Parse)?;
                    self.strings.get(i).ok_or(Parse)?
                } else {
                    &cell.value
                };
                append(&mut self.body, value)?;
                append(&mut self.body, "\t")?;
            }
            ("worksheet", "row") | ("document" | "sld", "p") => append(&mut self.body, "\n")?,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn parse(&mut self, root: &str, bytes: &[u8], deadline: Instant) -> Result<()> {
        let mut src = std::str::from_utf8(bytes)
            .map_err(|_| Parse)?
            .trim_start_matches('\u{feff}');
        if !src.chars().all(valid) {
            return Err(Parse);
        }
        let sheet = matches!(root, "sst" | "worksheet");
        let mut stack: Vec<(&str, &str)> = Vec::new();
        let mut seen_root = false;
        let mut skip = None;
        let mut cell = Cell::default();
        while !src.is_empty() {
            if Instant::now() >= deadline {
                return Err(Limit);
            }
            if let Some(rest) = src.strip_prefix("<!--") {
                let (comment, tail) = rest.split_once("-->").ok_or(Parse)?;
                if comment.contains("--") {
                    return Err(Parse);
                }
                src = tail;
                continue;
            }
            if let Some(rest) = src.strip_prefix("<?") {
                src = rest.split_once("?>").ok_or(Parse)?.1;
                continue;
            }
            if !src.starts_with('<') || src.starts_with("<![CDATA[") {
                let text = if let Some(rest) = src.strip_prefix("<![CDATA[") {
                    if stack.is_empty() {
                        return Err(Parse);
                    }
                    let (data, tail) = rest.split_once("]]>").ok_or(Parse)?;
                    src = tail;
                    Cow::Borrowed(data)
                } else {
                    let (data, tail) = src.split_at(src.find('<').unwrap_or(src.len()));
                    if data.contains("]]>") || (stack.is_empty() && !data.trim_ascii().is_empty()) {
                        return Err(Parse);
                    }
                    src = tail;
                    decode(data)?
                };
                if skip.is_none()
                    && let Some(&(_, tag)) = stack.last()
                    && (tag == "t" || (root == "worksheet" && tag == "v"))
                {
                    append(
                        if sheet {
                            &mut cell.value
                        } else {
                            &mut self.body
                        },
                        &text,
                    )?;
                }
                continue;
            }
            src = &src[1..];
            if let Some(rest) = src.strip_prefix('/') {
                src = rest;
                if stack.last().map(|x| x.0) != Some(name(&mut src)?) {
                    return Err(Parse);
                }
                src = src.trim_ascii_start().strip_prefix('>').ok_or(Parse)?;
            } else {
                let full = name(&mut src)?;
                let tag = full.rsplit(':').next().ok_or(Parse)?;
                if stack.is_empty() {
                    if seen_root || tag != root {
                        return Err(Parse);
                    }
                    seen_root = true;
                }
                self.nodes += 1;
                if stack.len() >= 64 || self.nodes > 250_000 {
                    return Err(Limit);
                }
                let (empty, shared) = attributes(&mut src)?;
                if skip.is_none() {
                    if tag == "Fallback" || (sheet && tag == "rPh") {
                        skip = Some(stack.len());
                    } else if sheet && matches!(tag, "si" | "c") {
                        if stack.iter().any(|x| matches!(x.1, "si" | "c")) {
                            return Err(Parse);
                        }
                        cell.value.clear();
                        cell.shared = shared;
                    } else if root == "document"
                        && tag == "tab"
                        && stack.last().is_some_and(|x| x.1 == "r")
                    {
                        append(&mut self.body, "\t")?;
                    } else if !sheet && tag == "br" {
                        append(&mut self.body, "\n")?;
                    }
                }
                stack.push((full, tag));
                if !empty {
                    continue;
                }
            }
            let (_, tag) = stack.pop().ok_or(Parse)?;
            if skip.is_none() {
                self.end(root, tag, &mut cell)?;
            } else if skip == Some(stack.len()) {
                skip = None;
            }
        }
        if !seen_root || !stack.is_empty() {
            return Err(Parse);
        }
        if matches!(root, "worksheet" | "sld") {
            append(&mut self.body, "\n")?;
        }
        if Instant::now() >= deadline {
            return Err(Limit);
        }
        Ok(())
    }

    pub(super) fn finish(self) -> String {
        self.body.trim().to_owned()
    }
}
