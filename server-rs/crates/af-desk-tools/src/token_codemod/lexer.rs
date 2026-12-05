use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Number,
    Punct,
    Literal,
    Lifetime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    pub line: usize,
}

impl Token {
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }

    pub fn is_punct(&self, src: &str, punct: &str) -> bool {
        self.kind == Kind::Punct && self.text(src) == punct
    }

    pub fn is_ident(&self, src: &str, ident: &str) -> bool {
        self.kind == Kind::Ident && self.text(src) == ident
    }
}

pub fn tokenize(src: &str) -> Vec<Token> {
    let mut lexer = Lexer {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        line: 1,
        tokens: Vec::new(),
    };
    lexer.run();
    lexer.tokens
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    tokens: Vec<Token>,
}

impl Lexer<'_> {
    fn peek(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn advance_to(&mut self, end: usize) {
        let end = end.min(self.bytes.len());
        self.line += self.bytes[self.pos..end]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        self.pos = end;
    }

    fn push(&mut self, kind: Kind, start: usize, start_line: usize) {
        self.tokens.push(Token {
            kind,
            start,
            end: self.pos,
            line: start_line,
        });
    }

    fn run(&mut self) {
        while let Some(b) = self.peek(0) {
            let start = self.pos;
            let start_line = self.line;
            if b.is_ascii_whitespace() {
                self.advance_to(start + 1);
                continue;
            }
            if b == b'/' && self.peek(1) == Some(b'/') {
                let end = self.src[start..]
                    .find('\n')
                    .map_or(self.bytes.len(), |i| start + i);
                self.advance_to(end);
                continue;
            }
            if b == b'/' && self.peek(1) == Some(b'*') {
                let end = self.block_comment_end(start);
                self.advance_to(end);
                continue;
            }
            if let Some(end) = self.string_end(start) {
                self.advance_to(end);
                self.push(Kind::Literal, start, start_line);
                continue;
            }
            if b == b'\'' || (b == b'b' && self.peek(1) == Some(b'\'')) {
                let quote = if b == b'b' { start + 1 } else { start };
                if let Some(end) = self.char_literal_end(quote) {
                    self.advance_to(end);
                    self.push(Kind::Literal, start, start_line);
                    continue;
                }
                if b == b'\'' {
                    let end = ident_end(self.bytes, start + 1);
                    self.advance_to(end.max(start + 1));
                    self.push(Kind::Lifetime, start, start_line);
                    continue;
                }
            }
            if b == b'r' && self.peek(1) == Some(b'#') && self.peek(2).is_some_and(is_ident_start) {
                let end = ident_end(self.bytes, start + 2);
                self.advance_to(end);
                self.push(Kind::Ident, start, start_line);
                continue;
            }
            if is_ident_start(b) {
                let end = ident_end(self.bytes, start);
                self.advance_to(end);
                self.push(Kind::Ident, start, start_line);
                continue;
            }
            if b.is_ascii_digit() {
                let end = number_end(self.bytes, start);
                self.advance_to(end);
                self.push(Kind::Number, start, start_line);
                continue;
            }
            let width = self.src[start..].chars().next().map_or(1, char::len_utf8);
            self.advance_to(start + width);
            self.push(Kind::Punct, start, start_line);
        }
    }

    fn block_comment_end(&self, start: usize) -> usize {
        let mut depth = 0usize;
        let mut i = start;
        while i + 1 < self.bytes.len() {
            match (self.bytes[i], self.bytes[i + 1]) {
                (b'/', b'*') => {
                    depth += 1;
                    i += 2;
                }
                (b'*', b'/') => {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        return i;
                    }
                }
                _ => i += 1,
            }
        }
        self.bytes.len()
    }

    fn string_end(&self, start: usize) -> Option<usize> {
        let mut i = start;
        while i < self.bytes.len() && matches!(self.bytes[i], b'b' | b'c') && i - start < 1 {
            i += 1;
        }
        if self.bytes.get(i) == Some(&b'r') {
            let mut j = i + 1;
            while self.bytes.get(j) == Some(&b'#') {
                j += 1;
            }
            if self.bytes.get(j) == Some(&b'"') {
                let hashes = j - i - 1;
                let closing = format!("\"{}", "#".repeat(hashes));
                let body = j + 1;
                return Some(
                    self.src[body..]
                        .find(&closing)
                        .map_or(self.bytes.len(), |k| body + k + closing.len()),
                );
            }
            return None;
        }
        if self.bytes.get(i) != Some(&b'"') {
            return None;
        }
        let mut k = i + 1;
        while k < self.bytes.len() {
            match self.bytes[k] {
                b'\\' => k += 2,
                b'"' => return Some(k + 1),
                _ => k += 1,
            }
        }
        Some(self.bytes.len())
    }

    fn char_literal_end(&self, quote: usize) -> Option<usize> {
        let rest = &self.src[quote + 1..];
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;
        if first == '\\' {
            let (escaped_at, escaped) = chars.next()?;
            let after_escape = escaped_at + escaped.len_utf8();
            let close = rest[after_escape..].find('\'')?;
            return Some(quote + 1 + after_escape + close + 1);
        }
        let (second_at, second) = chars.next()?;
        (second == '\'').then_some(quote + 1 + second_at + 1)
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn ident_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && is_ident_continue(bytes[i]) {
        i += 1;
    }
    i
}

fn number_end(bytes: &[u8], start: usize) -> usize {
    let is_radix =
        bytes.get(start) == Some(&b'0') && matches!(bytes.get(start + 1), Some(b'x' | b'o' | b'b'));
    let mut i = ident_end(bytes, start);
    if is_radix {
        return i;
    }
    if bytes.get(i) == Some(&b'.') {
        match bytes.get(i + 1) {
            Some(b) if b.is_ascii_digit() => i = ident_end(bytes, i + 1),
            Some(b) if *b == b'.' || is_ident_start(*b) => return i,
            _ => i += 1,
        }
    }
    if matches!(bytes.get(i - 1), Some(b'e' | b'E'))
        && matches!(bytes.get(i), Some(b'+' | b'-'))
        && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
    {
        i = ident_end(bytes, i + 1);
    }
    i
}

pub fn parse_number(text: &str) -> Option<f32> {
    let cleaned: String = text.chars().filter(|c| *c != '_').collect();
    if cleaned.starts_with("0x") || cleaned.starts_with("0o") || cleaned.starts_with("0b") {
        return None;
    }
    let body = ["f32", "f64"]
        .iter()
        .find_map(|suffix| cleaned.strip_suffix(suffix))
        .unwrap_or(&cleaned);
    if body
        .bytes()
        .any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E')
    {
        return None;
    }
    body.parse::<f32>().ok()
}

pub fn outer_attribute_end(src: &str, tokens: &[Token], hash: usize) -> Option<usize> {
    let open = hash + 1;
    let is_outer = tokens.get(hash).is_some_and(|t| t.is_punct(src, "#"))
        && tokens.get(open).is_some_and(|t| t.is_punct(src, "["));
    if !is_outer {
        return None;
    }
    let mut depth = 0usize;
    for (offset, token) in tokens[open..].iter().enumerate() {
        if token.is_punct(src, "[") {
            depth += 1;
        } else if token.is_punct(src, "]") {
            depth -= 1;
            if depth == 0 {
                return Some(open + offset + 1);
            }
        }
    }
    None
}

pub fn attributes_before(src: &str, tokens: &[Token], item: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut end = item;
    while end > 0 && tokens[end - 1].is_punct(src, "]") {
        let mut depth = 0usize;
        let mut open = None;
        for k in (0..end).rev() {
            if tokens[k].is_punct(src, "]") {
                depth += 1;
            } else if tokens[k].is_punct(src, "[") {
                depth -= 1;
                if depth == 0 {
                    open = Some(k);
                    break;
                }
            }
        }
        let Some(open) = open.filter(|o| *o > 0 && tokens[o - 1].is_punct(src, "#")) else {
            break;
        };
        found.push(open + 1..end - 1);
        end = open - 1;
    }
    found
}

pub fn is_cfg_attribute(src: &str, body: &[Token]) -> bool {
    body.first().is_some_and(|t| t.is_ident(src, "cfg"))
}

pub fn is_test_attribute(src: &str, body: &[Token]) -> bool {
    let texts: Vec<&str> = body.iter().map(|t| t.text(src)).collect();
    match texts.as_slice() {
        ["test"] | ["cfg", "(", "test", ")"] => return true,
        [.., ":", ":", "test"] => return true,
        ["cfg", "(", "all", "(", rest @ ..] => {
            let mut depth = 0usize;
            for text in rest {
                match *text {
                    "(" => depth += 1,
                    ")" if depth == 0 => break,
                    ")" => depth -= 1,
                    "test" if depth == 0 => return true,
                    _ => {}
                }
            }
        }
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_quote_char_literals_do_not_swallow_code() {
        let src = "let q = ['\\'','\"']; let b = [b'\\'',b'\"']; let r = ['\\\\', '\\u{2019}']; px(7.0); matches!(c, '\\''|'\"'); \"px(8.0)\"";
        let numbers: Vec<&str> = texts(src)
            .into_iter()
            .filter(|(k, _)| *k == Kind::Number)
            .map(|(_, t)| t)
            .collect();
        assert_eq!(numbers, vec!["7.0"]);
    }

    #[test]
    fn reads_test_and_cfg_attributes() {
        let src = "#[cfg(test)] #[allow(x)] fn a() {} #[cfg(all(feature = \"x\", test))] fn b() {} #[cfg(not(test))] fn c() {} #[tokio::test] fn d() {}";
        let tokens = tokenize(src);
        let fns: Vec<usize> = (0..tokens.len())
            .filter(|i| tokens[*i].is_ident(src, "fn"))
            .collect();
        let test_flags: Vec<bool> = fns
            .iter()
            .map(|i| {
                attributes_before(src, &tokens, *i)
                    .into_iter()
                    .any(|r| is_test_attribute(src, &tokens[r]))
            })
            .collect();
        assert_eq!(test_flags, vec![true, true, false, true]);
        let cfg_count = attributes_before(src, &tokens, fns[0])
            .into_iter()
            .filter(|r| is_cfg_attribute(src, &tokens[r.clone()]))
            .count();
        assert_eq!(cfg_count, 1);
        assert_eq!(outer_attribute_end(src, &tokens, 0), Some(7));
    }

    fn texts(src: &str) -> Vec<(Kind, &str)> {
        tokenize(src)
            .into_iter()
            .map(|t| (t.kind, t.text(src)))
            .collect()
    }

    #[test]
    fn skips_comments_strings_and_chars() {
        let src = "a // px(1.0)\n/* px(2.0) /* x */ */ \"px(3.0)\" r#\"px(4.0)\"# 'x' '\\n' b'y' 'a px(5.0)";
        let kinds = texts(src);
        let numbers: Vec<&str> = kinds
            .iter()
            .filter(|(k, _)| *k == Kind::Number)
            .map(|(_, t)| *t)
            .collect();
        assert_eq!(numbers, vec!["5.0"]);
        assert!(kinds.contains(&(Kind::Lifetime, "'a")));
    }

    #[test]
    fn lexes_number_forms_and_lines() {
        let src = "10.\n10.5 1_0.0_f32 1e-3 0x1e-1 x.0 1..2";
        let tokens = tokenize(src);
        let numbers: Vec<(&str, usize)> = tokens
            .iter()
            .filter(|t| t.kind == Kind::Number)
            .map(|t| (t.text(src), t.line))
            .collect();
        assert_eq!(
            numbers,
            vec![
                ("10.", 1),
                ("10.5", 2),
                ("1_0.0_f32", 2),
                ("1e-3", 2),
                ("0x1e", 2),
                ("1", 2),
                ("0", 2),
                ("1", 2),
                ("2", 2),
            ]
        );
        assert_eq!(parse_number("10."), Some(10.0));
        assert_eq!(parse_number("1_0.0_f32"), Some(10.0));
        assert_eq!(parse_number("1e-3"), Some(0.001));
        assert_eq!(parse_number("0x1e"), None);
    }
}
