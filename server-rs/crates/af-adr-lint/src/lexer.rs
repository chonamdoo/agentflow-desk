use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    TsJs { is_jsx: bool },
    Kotlin,
    Swift,
    Python,
}

impl Language {
    pub fn from_path(path: &str) -> Option<Self> {
        let ext = Path::new(path).extension()?.to_str()?;
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "js" | "mjs" | "cjs" | "mts" | "cts" => Some(Self::TsJs { is_jsx: false }),
            "tsx" | "jsx" => Some(Self::TsJs { is_jsx: true }),
            "kt" | "kts" => Some(Self::Kotlin),
            "swift" => Some(Self::Swift),
            "py" | "pyi" => Some(Self::Python),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentKind {
    Line,
    Block,
    DocLine,
    InnerDocLine,
    DocBlock,
    InnerDocBlock,
}

impl CommentKind {
    pub fn is_doc(self) -> bool {
        matches!(
            self,
            Self::DocLine | Self::InnerDocLine | Self::DocBlock | Self::InnerDocBlock
        )
    }

    pub fn is_inner_doc(self) -> bool {
        matches!(self, Self::InnerDocLine | Self::InnerDocBlock)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentSpan {
    pub kind: CommentKind,
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub start_col: usize,
    pub raw: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringLiteral {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub raw: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: usize,
    pub end: usize,
}

impl ByteRange {
    pub fn contains_offset(self, offset: usize) -> bool {
        offset >= self.start && offset < self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind {
    PubEnum,
    PubTrait,
    TraitImpl,
    PubMod,
    PrivateMod,
    Class,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerSpan {
    pub kind: ContainerKind,
    pub range: ByteRange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineView {
    pub line_no: usize,
    pub code_only: String,
    pub code_no_strings: String,
}

#[derive(Debug, Clone)]
pub struct LexedFile {
    pub language: Language,
    pub normalized_source: String,
    pub code_only: String,
    pub code_no_strings: String,
    pub lines: Vec<String>,
    pub line_starts: Vec<usize>,
    pub line_views: Vec<LineView>,
    pub comments: Vec<CommentSpan>,
    pub strings: Vec<StringLiteral>,
    pub jsx_texts: Vec<StringLiteral>,
    pub body_ranges: Vec<ByteRange>,
    pub containers: Vec<ContainerSpan>,
    pub test_ranges: Vec<ByteRange>,
}

impl LexedFile {
    pub fn is_in_body(&self, byte_offset: usize) -> bool {
        self.body_ranges
            .iter()
            .any(|range| range.contains_offset(byte_offset))
    }

    pub fn is_line_in_test(&self, line_no: usize) -> bool {
        let Some(offset) = self.line_start_offset(line_no) else {
            return false;
        };
        self.test_ranges
            .iter()
            .any(|range| range.contains_offset(offset))
    }

    pub fn line_start_offset(&self, line_no: usize) -> Option<usize> {
        line_no
            .checked_sub(1)
            .and_then(|idx| self.line_starts.get(idx).copied())
    }

    pub fn line_view(&self, line_no: usize) -> Option<&LineView> {
        line_no
            .checked_sub(1)
            .and_then(|idx| self.line_views.get(idx))
    }

    pub fn innermost_container(&self, byte_offset: usize) -> Option<ContainerKind> {
        self.containers
            .iter()
            .filter(|c| c.range.contains_offset(byte_offset))
            .min_by_key(|c| c.range.end - c.range.start)
            .map(|c| c.kind)
    }

    pub fn line_of_offset(&self, offset: usize) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(idx) => idx + 1,
            Err(idx) => idx.max(1),
        }
    }
}

pub fn lex_source(language: Language, source: &str) -> LexedFile {
    lex_source_inner(language, source, true)
}

pub(crate) fn lex_code_scan(language: Language, source: &str) -> LexedFile {
    lex_source_inner(language, source, false)
}

fn lex_source_inner(language: Language, source: &str, full: bool) -> LexedFile {
    let normalized = source.replace("\r\n", "\n");
    let line_starts = compute_line_starts(&normalized);
    let mut scanner = Scanner::new(language, &normalized);
    scanner.scan_all();

    let code_only = String::from_utf8(scanner.code_only).unwrap_or_default();
    let code_no_strings = String::from_utf8(scanner.code_no_strings).unwrap_or_default();
    let comments = scanner.comments;
    let strings = scanner.strings;
    let jsx_texts = scanner.jsx_texts;
    let (lines, line_views, body_ranges, containers, test_ranges) = if full {
        let lines: Vec<String> = normalized.split('\n').map(str::to_string).collect();
        let code_only_lines: Vec<&str> = code_only.split('\n').collect();
        let code_no_str_lines: Vec<&str> = code_no_strings.split('\n').collect();

        let mut line_views = Vec::with_capacity(lines.len());
        for idx in 0..lines.len() {
            line_views.push(LineView {
                line_no: idx + 1,
                code_only: code_only_lines.get(idx).copied().unwrap_or("").to_string(),
                code_no_strings: code_no_str_lines
                    .get(idx)
                    .copied()
                    .unwrap_or("")
                    .to_string(),
            });
        }

        let (body_ranges, containers, test_ranges) = analyze_scopes(language, &code_no_strings);
        (lines, line_views, body_ranges, containers, test_ranges)
    } else {
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new())
    };

    LexedFile {
        language,
        normalized_source: normalized,
        code_only,
        code_no_strings,
        lines,
        line_starts,
        line_views,
        comments,
        strings,
        jsx_texts,
        body_ranges,
        containers,
        test_ranges,
    }
}

fn compute_line_starts(src: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in src.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InterpMode {
    JsTemplate {
        brace_depth: usize,
    },
    JsxExpr {
        brace_depth: usize,
        saved_jsx_depth: usize,
    },
    JsxAttrExpr {
        brace_depth: usize,
        saved_jsx_depth: usize,
    },
    KotlinString {
        brace_depth: usize,
    },
    SwiftString {
        paren_depth: usize,
        hash_count: usize,
        multiline: bool,
    },
}

struct Scanner<'a> {
    language: Language,
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
    code_only: Vec<u8>,
    code_no_strings: Vec<u8>,
    comments: Vec<CommentSpan>,
    strings: Vec<StringLiteral>,
    jsx_texts: Vec<StringLiteral>,
    brace_depth: usize,
    paren_depth: usize,
    jsx_depth: usize,
    pending_ts_interface: bool,
    in_ts_interface_depth: Option<usize>,
    in_ts_type_alias: bool,
    interp_stack: Vec<InterpMode>,
    prev_sig_token: String,
    prev_non_ws_byte: Option<u8>,
}

impl<'a> Scanner<'a> {
    fn new(language: Language, src: &'a str) -> Self {
        let len = src.len();
        Self {
            language,
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            col: 1,
            code_only: Vec::with_capacity(len),
            code_no_strings: Vec::with_capacity(len),
            comments: Vec::new(),
            strings: Vec::new(),
            jsx_texts: Vec::new(),
            brace_depth: 0,
            paren_depth: 0,
            jsx_depth: 0,
            pending_ts_interface: false,
            in_ts_interface_depth: None,
            in_ts_type_alias: false,
            interp_stack: Vec::new(),
            prev_sig_token: String::new(),
            prev_non_ws_byte: None,
        }
    }

    fn scan_all(&mut self) {
        while self.pos < self.bytes.len() {
            if self.try_resume_interpolation() {
                continue;
            }
            let b = self.bytes[self.pos];

            if matches!(self.language, Language::Python) {
                if b == b'#' {
                    self.scan_line_comment();
                    continue;
                }
                if self.try_scan_python_string() {
                    continue;
                }
                self.consume_code_step();
                continue;
            }

            if b == b'/' && self.peek(1) == Some(b'/') {
                self.scan_line_comment();
                continue;
            }
            if b == b'/' && self.peek(1) == Some(b'*') {
                self.scan_block_comment();
                continue;
            }

            match self.language {
                Language::Rust => {
                    if self.try_scan_rust_raw_string()
                        || self.try_scan_rust_quoted_string()
                        || self.try_scan_rust_char_literal()
                    {
                        continue;
                    }
                }
                Language::TsJs { is_jsx } => {
                    if is_jsx && b == b'<' && self.try_scan_jsx_open_tag() {
                        continue;
                    }
                    if b == b'"' || b == b'\'' {
                        self.scan_js_quoted_string(b);
                        continue;
                    }
                    if b == b'`' {
                        self.scan_js_template_start();
                        continue;
                    }
                    if b == b'/' && self.try_scan_js_regex(is_jsx) {
                        continue;
                    }
                }
                Language::Kotlin => {
                    if self.starts_with(b"\"\"\"") {
                        self.scan_kotlin_raw_string();
                        continue;
                    }
                    if b == b'"' {
                        self.scan_kotlin_string_start();
                        continue;
                    }
                    if b == b'\'' {
                        self.scan_simple_char_literal();
                        continue;
                    }
                }
                Language::Swift => {
                    if self.try_scan_swift_string_start() {
                        continue;
                    }
                }
                Language::Python => {}
            }

            self.consume_code_step();
        }
    }

    fn try_resume_interpolation(&mut self) -> bool {
        let Some(&top) = self.interp_stack.last() else {
            return false;
        };
        let b = self.bytes[self.pos];
        match top {
            InterpMode::JsTemplate { brace_depth }
                if b == b'}' && self.brace_depth == brace_depth =>
            {
                self.interp_stack.pop();
                self.push_code_byte(b);
                self.scan_js_template_body();
                true
            }
            InterpMode::JsxExpr {
                brace_depth,
                saved_jsx_depth,
            } if b == b'}' && self.brace_depth == brace_depth => {
                self.interp_stack.pop();
                self.push_code_byte(b);
                self.jsx_depth = saved_jsx_depth;
                self.scan_jsx_text();
                true
            }
            InterpMode::JsxAttrExpr {
                brace_depth,
                saved_jsx_depth,
            } if b == b'}' && self.brace_depth == brace_depth => {
                self.interp_stack.pop();
                self.push_code_byte(b);
                self.jsx_depth = saved_jsx_depth;
                self.scan_jsx_open_tag_tail();
                true
            }
            InterpMode::KotlinString { brace_depth }
                if b == b'}' && self.brace_depth == brace_depth =>
            {
                self.interp_stack.pop();
                self.push_code_byte(b);
                self.scan_kotlin_string_body();
                true
            }
            InterpMode::SwiftString {
                paren_depth,
                hash_count,
                multiline,
            } if b == b')' && self.paren_depth == paren_depth => {
                self.interp_stack.pop();
                self.push_code_byte(b);
                self.scan_swift_string_body(hash_count, multiline);
                true
            }
            _ => false,
        }
    }

    fn consume_code_step(&mut self) {
        let b = self.bytes[self.pos];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = self.pos;
            while self.pos < self.bytes.len() {
                let c = self.bytes[self.pos];
                if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' {
                    self.push_code_byte(c);
                } else {
                    break;
                }
            }
            let ident = &self.src[start..self.pos];
            if matches!(self.language, Language::TsJs { is_jsx: true }) && self.jsx_depth == 0 {
                self.update_ts_type_context_ident(ident);
            }
            self.prev_sig_token = ident.to_string();
            self.prev_non_ws_byte = self.bytes.get(self.pos.saturating_sub(1)).copied();
            return;
        }

        if b == b'=' && self.peek(1) == Some(b'>') {
            self.push_code_byte(b'=');
            self.push_code_byte(b'>');
            self.prev_sig_token = "=>".to_string();
            self.prev_non_ws_byte = Some(b'>');
            return;
        }

        if b == b'{' {
            self.brace_depth += 1;
            if self.pending_ts_interface {
                self.pending_ts_interface = false;
                self.in_ts_interface_depth = Some(self.brace_depth);
            }
        } else if b == b'}' {
            self.brace_depth = self.brace_depth.saturating_sub(1);
            if let Some(depth) = self.in_ts_interface_depth
                && self.brace_depth < depth
            {
                self.in_ts_interface_depth = None;
            }
        } else if b == b'(' {
            self.paren_depth += 1;
        } else if b == b')' {
            self.paren_depth = self.paren_depth.saturating_sub(1);
        } else if b == b';' && self.brace_depth == 0 {
            self.pending_ts_interface = false;
            self.in_ts_type_alias = false;
        }

        let ch_len = self.src[self.pos..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        let start = self.pos;
        for _ in 0..ch_len {
            let byte = self.bytes[self.pos];
            self.push_code_byte(byte);
        }
        if !b.is_ascii_whitespace() {
            self.prev_sig_token = self.src[start..self.pos].to_string();
            self.prev_non_ws_byte = Some(b);
        }
    }

    fn update_ts_type_context_ident(&mut self, ident: &str) {
        if self.prev_non_ws_byte == Some(b'.') {
            return;
        }
        let at_decl_start = self.prev_sig_token.is_empty()
            || matches!(
                self.prev_sig_token.as_str(),
                ";" | "{" | "}" | "export" | "declare"
            );
        if self.brace_depth == 0 {
            match ident {
                "interface" if at_decl_start => {
                    self.pending_ts_interface = true;
                    self.in_ts_type_alias = false;
                }
                "type" if at_decl_start => {
                    self.in_ts_type_alias = true;
                }
                "const" | "let" | "var" | "function" | "class" | "return" | "import" | "export"
                    if self.in_ts_type_alias =>
                {
                    self.in_ts_type_alias = false;
                }
                _ => {}
            }
        }
    }

    fn push_code_byte(&mut self, b: u8) {
        self.code_only.push(b);
        self.code_no_strings.push(b);
        self.advance_byte(b);
    }

    fn push_comment_byte(&mut self, b: u8) {
        let masked = if b == b'\n' { b'\n' } else { b' ' };
        self.code_only.push(masked);
        self.code_no_strings.push(masked);
        self.advance_byte(b);
    }

    fn push_string_byte(&mut self, b: u8) {
        self.code_only.push(b);
        let masked = if b == b'\n' { b'\n' } else { b' ' };
        self.code_no_strings.push(masked);
        self.advance_byte(b);
    }

    fn advance_byte(&mut self, b: u8) {
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
    }

    fn peek(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn starts_with(&self, needle: &[u8]) -> bool {
        self.bytes[self.pos..].starts_with(needle)
    }

    fn prev_is_ident_char(&self) -> bool {
        self.pos > 0 && {
            let prev = self.bytes[self.pos - 1];
            prev.is_ascii_alphanumeric() || prev == b'_'
        }
    }

    fn scan_line_comment(&mut self) {
        let start_byte = self.pos;
        let start_line = self.line;
        let start_col = self.col;
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
            let b = self.bytes[self.pos];
            self.push_comment_byte(b);
        }
        let end_byte = self.pos;
        let raw = self.src[start_byte..end_byte].to_string();
        let (kind, content) = classify_line_comment(self.language, &raw);
        self.comments.push(CommentSpan {
            kind,
            start_byte,
            end_byte,
            start_line,
            end_line: self.line,
            start_col,
            raw,
            content,
        });
    }

    fn scan_block_comment(&mut self) {
        let start_byte = self.pos;
        let start_line = self.line;
        let start_col = self.col;
        let nested = !matches!(self.language, Language::TsJs { .. });

        self.push_comment_byte(b'/');
        self.push_comment_byte(b'*');
        let mut depth = 1usize;

        while self.pos < self.bytes.len() && depth > 0 {
            if nested && self.bytes[self.pos] == b'/' && self.peek(1) == Some(b'*') {
                depth += 1;
                self.push_comment_byte(b'/');
                self.push_comment_byte(b'*');
                continue;
            }
            if self.bytes[self.pos] == b'*' && self.peek(1) == Some(b'/') {
                depth -= 1;
                self.push_comment_byte(b'*');
                self.push_comment_byte(b'/');
                continue;
            }
            let b = self.bytes[self.pos];
            self.push_comment_byte(b);
        }

        let end_byte = self.pos;
        let raw = self.src[start_byte..end_byte].to_string();
        let (kind, content) = classify_block_comment(self.language, &raw);
        self.comments.push(CommentSpan {
            kind,
            start_byte,
            end_byte,
            start_line,
            end_line: self.line,
            start_col,
            raw,
            content,
        });
    }

    fn try_scan_rust_raw_string(&mut self) -> bool {
        if self.prev_is_ident_char() {
            return false;
        }
        let mut cursor = self.pos;
        if self.bytes.get(cursor) == Some(&b'b') || self.bytes.get(cursor) == Some(&b'c') {
            cursor += 1;
        }
        if self.bytes.get(cursor) != Some(&b'r') {
            return false;
        }
        cursor += 1;
        let mut hashes = 0usize;
        while self.bytes.get(cursor) == Some(&b'#') {
            hashes += 1;
            cursor += 1;
        }
        if self.bytes.get(cursor) != Some(&b'"') {
            return false;
        }

        let start_byte = self.pos;
        let start_line = self.line;
        let prefix_len = (cursor + 1) - self.pos;
        for _ in 0..prefix_len {
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
        }
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            if self.bytes[self.pos] == b'"' && self.has_hashes_after(self.pos + 1, hashes) {
                value_end = self.pos;
                self.push_string_byte(b'"');
                for _ in 0..hashes {
                    self.push_string_byte(b'#');
                }
                break;
            }
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
            value_end = self.pos;
        }

        self.record_string(start_byte, start_line, value_start, value_end);
        true
    }

    fn try_scan_rust_quoted_string(&mut self) -> bool {
        let b = self.bytes[self.pos];
        let has_prefix = if b == b'"' {
            false
        } else if (b == b'b' || b == b'c')
            && self.peek(1) == Some(b'"')
            && !self.prev_is_ident_char()
        {
            true
        } else {
            return false;
        };

        let start_byte = self.pos;
        let start_line = self.line;
        if has_prefix {
            let p = self.bytes[self.pos];
            self.push_string_byte(p);
        }
        self.push_string_byte(b'"');
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' {
                self.push_string_byte(cur);
                if self.pos < self.bytes.len() {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                value_end = self.pos;
                continue;
            }
            if cur == b'"' {
                value_end = self.pos;
                self.push_string_byte(cur);
                break;
            }
            self.push_string_byte(cur);
            value_end = self.pos;
        }

        self.record_string(start_byte, start_line, value_start, value_end);
        true
    }

    fn try_scan_rust_char_literal(&mut self) -> bool {
        let b = self.bytes[self.pos];
        let quote_pos = if b == b'\'' {
            self.pos
        } else if b == b'b' && self.peek(1) == Some(b'\'') && !self.prev_is_ident_char() {
            self.pos + 1
        } else {
            return false;
        };

        let next_pos = quote_pos + 1;
        if next_pos >= self.bytes.len() {
            return false;
        }

        let end_quote_pos = if self.bytes[next_pos] == b'\\' {
            let mut cursor = next_pos + 1;
            if cursor >= self.bytes.len() {
                return false;
            }
            match self.bytes[cursor] {
                b'x' => cursor += 3,
                b'u' if self.bytes.get(cursor + 1) == Some(&b'{') => {
                    cursor += 2;
                    while cursor < self.bytes.len()
                        && self.bytes[cursor] != b'}'
                        && self.bytes[cursor] != b'\n'
                    {
                        cursor += 1;
                    }
                    if self.bytes.get(cursor) == Some(&b'}') {
                        cursor += 1;
                    }
                }
                _ => cursor += 1,
            }
            if self.bytes.get(cursor) == Some(&b'\'') {
                Some(cursor)
            } else {
                None
            }
        } else {
            let ch = self.src[next_pos..].chars().next();
            match ch {
                Some(c) if c != '\'' && c != '\n' => {
                    let after = next_pos + c.len_utf8();
                    if self.bytes.get(after) == Some(&b'\'') {
                        Some(after)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };

        let Some(end_quote) = end_quote_pos else {
            return false;
        };

        while self.pos <= end_quote {
            let byte = self.bytes[self.pos];
            self.push_string_byte(byte);
        }
        self.prev_sig_token = "'".to_string();
        self.prev_non_ws_byte = Some(b'\'');
        true
    }

    fn scan_js_quoted_string(&mut self, quote: u8) {
        let start_byte = self.pos;
        let start_line = self.line;
        self.push_string_byte(quote);
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' {
                self.push_string_byte(cur);
                if self.pos < self.bytes.len() {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                value_end = self.pos;
                continue;
            }
            if cur == quote {
                value_end = self.pos;
                self.push_string_byte(cur);
                break;
            }
            if cur == b'\n' {
                value_end = self.pos;
                break;
            }
            self.push_string_byte(cur);
            value_end = self.pos;
        }

        self.record_string(start_byte, start_line, value_start, value_end);
    }

    fn scan_js_template_start(&mut self) {
        self.push_string_byte(b'`');
        self.scan_js_template_body();
    }

    fn scan_js_template_body(&mut self) {
        let start_byte = self.pos;
        let start_line = self.line;
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' {
                self.push_string_byte(cur);
                if self.pos < self.bytes.len() {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                value_end = self.pos;
                continue;
            }
            if cur == b'$' && self.peek(1) == Some(b'{') {
                value_end = self.pos;
                if value_end > value_start {
                    self.record_string(start_byte, start_line, value_start, value_end);
                }
                self.push_code_byte(b'$');
                self.push_code_byte(b'{');
                self.interp_stack.push(InterpMode::JsTemplate {
                    brace_depth: self.brace_depth,
                });
                self.prev_sig_token = "{".to_string();
                self.prev_non_ws_byte = Some(b'{');
                return;
            }
            if cur == b'`' {
                value_end = self.pos;
                self.push_string_byte(b'`');
                self.record_string(start_byte, start_line, value_start, value_end);
                return;
            }
            self.push_string_byte(cur);
            value_end = self.pos;
        }

        if value_end > value_start {
            self.record_string(start_byte, start_line, value_start, value_end);
        }
    }

    fn try_scan_js_regex(&mut self, is_jsx: bool) -> bool {
        if !can_start_js_regex(&self.prev_sig_token, is_jsx, self.prev_non_ws_byte) {
            return false;
        }
        let mut cursor = self.pos + 1;
        let mut in_class = false;
        let mut found_end = None;

        while cursor < self.bytes.len() {
            let c = self.bytes[cursor];
            if c == b'\n' {
                return false;
            }
            if c == b'\\' {
                cursor += 2;
                continue;
            }
            if c == b'[' {
                in_class = true;
            } else if c == b']' {
                in_class = false;
            } else if c == b'/' && !in_class {
                found_end = Some(cursor);
                break;
            }
            cursor += 1;
        }

        let Some(end_slash) = found_end else {
            return false;
        };
        let mut end = end_slash + 1;
        while end < self.bytes.len() && self.bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        while self.pos < end {
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
        }
        self.prev_sig_token = "/regex/".to_string();
        self.prev_non_ws_byte = Some(b'/');
        true
    }

    fn try_scan_jsx_open_tag(&mut self) -> bool {
        if self.in_ts_interface_depth.is_some() || self.in_ts_type_alias {
            return false;
        }
        if !can_start_jsx_tag(&self.prev_sig_token, self.prev_non_ws_byte) {
            return false;
        }
        let in_type_annotation = self.prev_non_ws_byte == Some(b':');
        if !is_valid_jsx_open_tag(self.bytes, self.pos, in_type_annotation) {
            return false;
        }
        self.scan_jsx_open_tag();
        true
    }

    fn scan_jsx_open_tag(&mut self) {
        self.push_code_byte(b'<');
        if self.peek(0) == Some(b'>') {
            self.push_code_byte(b'>');
            self.prev_sig_token = ">".to_string();
            self.prev_non_ws_byte = Some(b'>');
            self.jsx_depth += 1;
            self.scan_jsx_text();
            return;
        }
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b':') {
                self.push_code_byte(b);
            } else {
                break;
            }
        }
        self.scan_jsx_generic_arguments();
        self.scan_jsx_open_tag_tail();
    }

    fn scan_jsx_generic_arguments(&mut self) {
        if self.peek(0) != Some(b'<') {
            return;
        }
        let mut angle = 0usize;
        let mut brace = 0usize;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' || b == b'\'' {
                self.scan_js_quoted_string(b);
                continue;
            }
            let after_equals = self.pos > 0 && self.bytes[self.pos - 1] == b'=';
            match b {
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'<' => angle += 1,
                b'>' if !after_equals => angle = angle.saturating_sub(1),
                _ => {}
            }
            self.push_code_byte(b);
            if angle == 0 && brace == 0 {
                return;
            }
        }
    }

    fn scan_jsx_open_tag_tail(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'/' && self.peek(1) == Some(b'/') {
                self.scan_line_comment();
                continue;
            }
            if b == b'/' && self.peek(1) == Some(b'*') {
                self.scan_block_comment();
                continue;
            }
            if b == b'"' || b == b'\'' {
                self.scan_js_quoted_string(b);
                continue;
            }
            if b == b'{' {
                let saved_jsx_depth = self.jsx_depth;
                self.jsx_depth = 0;
                self.push_code_byte(b'{');
                self.interp_stack.push(InterpMode::JsxAttrExpr {
                    brace_depth: self.brace_depth,
                    saved_jsx_depth,
                });
                self.prev_sig_token = "{".to_string();
                self.prev_non_ws_byte = Some(b'{');
                return;
            }
            if b == b'/' && self.peek(1) == Some(b'>') {
                self.push_code_byte(b'/');
                self.push_code_byte(b'>');
                self.prev_sig_token = ">".to_string();
                self.prev_non_ws_byte = Some(b'>');
                if self.jsx_depth > 0 {
                    self.scan_jsx_text();
                }
                return;
            }
            if b == b'>' {
                self.push_code_byte(b'>');
                self.prev_sig_token = ">".to_string();
                self.prev_non_ws_byte = Some(b'>');
                self.jsx_depth += 1;
                self.scan_jsx_text();
                return;
            }
            self.push_code_byte(b);
        }
    }

    fn scan_jsx_text(&mut self) {
        let mut chunk_start = self.pos;
        let mut chunk_start_line = self.line;

        while self.pos < self.bytes.len() && self.jsx_depth > 0 {
            let b = self.bytes[self.pos];
            if b == b'{' {
                self.flush_jsx_text_chunk(chunk_start, chunk_start_line, self.pos);
                let saved_jsx_depth = self.jsx_depth;
                self.jsx_depth = 0;
                self.push_code_byte(b'{');
                self.interp_stack.push(InterpMode::JsxExpr {
                    brace_depth: self.brace_depth,
                    saved_jsx_depth,
                });
                self.prev_sig_token = "{".to_string();
                self.prev_non_ws_byte = Some(b'{');
                return;
            }
            if b == b'<' && self.peek(1) == Some(b'/') {
                self.flush_jsx_text_chunk(chunk_start, chunk_start_line, self.pos);
                self.push_code_byte(b'<');
                self.push_code_byte(b'/');
                while self.pos < self.bytes.len() {
                    let cur = self.bytes[self.pos];
                    self.push_code_byte(cur);
                    if cur == b'>' {
                        break;
                    }
                }
                self.jsx_depth = self.jsx_depth.saturating_sub(1);
                self.prev_sig_token = ">".to_string();
                self.prev_non_ws_byte = Some(b'>');
                chunk_start = self.pos;
                chunk_start_line = self.line;
                continue;
            }
            if b == b'<'
                && self
                    .peek(1)
                    .is_some_and(|n| n == b'>' || n.is_ascii_alphabetic() || n == b'_')
                && is_valid_jsx_open_tag(self.bytes, self.pos, false)
            {
                self.flush_jsx_text_chunk(chunk_start, chunk_start_line, self.pos);
                self.scan_jsx_open_tag();
                if self.jsx_depth == 0 {
                    return;
                }
                chunk_start = self.pos;
                chunk_start_line = self.line;
                continue;
            }
            self.push_string_byte(b);
        }

        self.flush_jsx_text_chunk(chunk_start, chunk_start_line, self.pos);
    }

    fn flush_jsx_text_chunk(&mut self, start_byte: usize, start_line: usize, end_byte: usize) {
        if end_byte <= start_byte || end_byte > self.src.len() {
            return;
        }
        let raw_slice = &self.src[start_byte..end_byte];
        if raw_slice.trim().is_empty() {
            return;
        }
        self.jsx_texts.push(StringLiteral {
            start_byte,
            end_byte,
            start_line,
            end_line: self.line,
            raw: raw_slice.to_string(),
            value: raw_slice.to_string(),
        });
    }

    fn scan_kotlin_raw_string(&mut self) {
        let start_byte = self.pos;
        let start_line = self.line;
        for _ in 0..3 {
            self.push_string_byte(b'"');
        }
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            if self.starts_with(b"\"\"\"") && self.peek(3) != Some(b'"') {
                value_end = self.pos;
                for _ in 0..3 {
                    self.push_string_byte(b'"');
                }
                break;
            }
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
            value_end = self.pos;
        }

        self.record_string(start_byte, start_line, value_start, value_end);
    }

    fn scan_kotlin_string_start(&mut self) {
        self.push_string_byte(b'"');
        self.scan_kotlin_string_body();
    }

    fn scan_kotlin_string_body(&mut self) {
        let start_byte = self.pos;
        let start_line = self.line;
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' {
                self.push_string_byte(cur);
                if self.pos < self.bytes.len() {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                value_end = self.pos;
                continue;
            }
            if cur == b'$' && self.peek(1) == Some(b'{') {
                value_end = self.pos;
                if value_end > value_start {
                    self.record_string(start_byte, start_line, value_start, value_end);
                }
                self.push_code_byte(b'$');
                self.push_code_byte(b'{');
                self.interp_stack.push(InterpMode::KotlinString {
                    brace_depth: self.brace_depth,
                });
                return;
            }
            if cur == b'"' {
                value_end = self.pos;
                self.push_string_byte(b'"');
                self.record_string(start_byte, start_line, value_start, value_end);
                return;
            }
            if cur == b'\n' {
                value_end = self.pos;
                break;
            }
            self.push_string_byte(cur);
            value_end = self.pos;
        }

        if value_end > value_start {
            self.record_string(start_byte, start_line, value_start, value_end);
        }
    }

    fn scan_simple_char_literal(&mut self) {
        self.push_string_byte(b'\'');
        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' {
                self.push_string_byte(cur);
                if self.pos < self.bytes.len() {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                continue;
            }
            if cur == b'\'' {
                self.push_string_byte(cur);
                break;
            }
            if cur == b'\n' {
                break;
            }
            self.push_string_byte(cur);
        }
    }

    fn try_scan_swift_string_start(&mut self) -> bool {
        let mut cursor = self.pos;
        let mut hash_count = 0usize;
        while self.bytes.get(cursor) == Some(&b'#') {
            hash_count += 1;
            cursor += 1;
        }
        if self.bytes.get(cursor) != Some(&b'"') {
            return false;
        }
        let multiline = self.bytes[cursor..].starts_with(b"\"\"\"");
        let open_quotes = if multiline { 3 } else { 1 };
        for _ in 0..(hash_count + open_quotes) {
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
        }
        self.scan_swift_string_body(hash_count, multiline);
        true
    }

    fn scan_swift_string_body(&mut self, hash_count: usize, multiline: bool) {
        let start_byte = self.pos;
        let start_line = self.line;
        let value_start = self.pos;
        let mut value_end = self.pos;

        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' && self.has_hashes_after(self.pos + 1, hash_count) {
                let after_hashes = self.pos + 1 + hash_count;
                if self.bytes.get(after_hashes) == Some(&b'(') {
                    value_end = self.pos;
                    if value_end > value_start {
                        self.record_string(start_byte, start_line, value_start, value_end);
                    }
                    for _ in 0..(1 + hash_count) {
                        let b = self.bytes[self.pos];
                        self.push_string_byte(b);
                    }
                    self.push_code_byte(b'(');
                    self.interp_stack.push(InterpMode::SwiftString {
                        paren_depth: self.paren_depth,
                        hash_count,
                        multiline,
                    });
                    return;
                }
                for _ in 0..(1 + hash_count) {
                    let b = self.bytes[self.pos];
                    self.push_string_byte(b);
                }
                if self.pos < self.bytes.len() {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                value_end = self.pos;
                continue;
            }
            if multiline {
                if self.starts_with(b"\"\"\"") && self.has_hashes_after(self.pos + 3, hash_count) {
                    value_end = self.pos;
                    for _ in 0..(3 + hash_count) {
                        let b = self.bytes[self.pos];
                        self.push_string_byte(b);
                    }
                    self.record_string(start_byte, start_line, value_start, value_end);
                    return;
                }
            } else {
                if cur == b'"' && self.has_hashes_after(self.pos + 1, hash_count) {
                    value_end = self.pos;
                    for _ in 0..(1 + hash_count) {
                        let b = self.bytes[self.pos];
                        self.push_string_byte(b);
                    }
                    self.record_string(start_byte, start_line, value_start, value_end);
                    return;
                }
                if cur == b'\n' {
                    value_end = self.pos;
                    break;
                }
            }
            self.push_string_byte(cur);
            value_end = self.pos;
        }

        if value_end > value_start {
            self.record_string(start_byte, start_line, value_start, value_end);
        }
    }

    fn try_scan_python_string(&mut self) -> bool {
        let mut prefix_len = 0usize;
        let mut is_raw = false;
        if !self.prev_is_ident_char() {
            while prefix_len < 2 {
                let Some(ch) = self.peek(prefix_len) else {
                    break;
                };
                if matches!(ch, b'r' | b'R' | b'u' | b'U' | b'b' | b'B' | b'f' | b'F') {
                    if matches!(ch, b'r' | b'R') {
                        is_raw = true;
                    }
                    prefix_len += 1;
                } else {
                    break;
                }
            }
        }
        let Some(quote) = self.peek(prefix_len) else {
            return false;
        };
        if quote != b'"' && quote != b'\'' {
            return false;
        }
        let start_byte = self.pos;
        let start_line = self.line;
        for _ in 0..prefix_len {
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
        }
        let is_triple = self.peek(1) == Some(quote) && self.peek(2) == Some(quote);
        if is_triple {
            for _ in 0..3 {
                let b = self.bytes[self.pos];
                self.push_string_byte(b);
            }
        } else {
            let b = self.bytes[self.pos];
            self.push_string_byte(b);
        }
        let value_start = self.pos;
        let mut value_end = value_start;

        while self.pos < self.bytes.len() {
            let cur = self.bytes[self.pos];
            if cur == b'\\' {
                self.push_string_byte(cur);
                if self.pos < self.bytes.len()
                    && (!is_raw || self.bytes[self.pos] == quote || self.bytes[self.pos] == b'\\')
                {
                    let esc = self.bytes[self.pos];
                    self.push_string_byte(esc);
                }
                value_end = self.pos;
                continue;
            }
            if is_triple {
                if cur == quote && self.peek(1) == Some(quote) && self.peek(2) == Some(quote) {
                    value_end = self.pos;
                    for _ in 0..3 {
                        let b = self.bytes[self.pos];
                        self.push_string_byte(b);
                    }
                    self.record_string(start_byte, start_line, value_start, value_end);
                    return true;
                }
            } else {
                if cur == quote {
                    value_end = self.pos;
                    self.push_string_byte(cur);
                    self.record_string(start_byte, start_line, value_start, value_end);
                    return true;
                }
                if cur == b'\n' {
                    value_end = self.pos;
                    break;
                }
            }
            self.push_string_byte(cur);
            value_end = self.pos;
        }

        self.record_string(start_byte, start_line, value_start, value_end);
        true
    }

    fn has_hashes_after(&self, start: usize, count: usize) -> bool {
        if start + count > self.bytes.len() {
            return false;
        }
        self.bytes[start..start + count].iter().all(|&b| b == b'#')
    }

    fn record_string(
        &mut self,
        start_byte: usize,
        start_line: usize,
        value_start: usize,
        value_end: usize,
    ) {
        let end_byte = self.pos;
        if start_byte < self.code_no_strings.len() && self.code_no_strings[start_byte] == b' ' {
            self.code_no_strings[start_byte] = b'"';
        }
        let raw = self.src[start_byte..end_byte].to_string();
        let value = if value_end >= value_start && value_end <= self.src.len() {
            self.src[value_start..value_end].to_string()
        } else {
            String::new()
        };
        self.strings.push(StringLiteral {
            start_byte,
            end_byte,
            start_line,
            end_line: self.line,
            raw,
            value,
        });
        self.prev_sig_token = "\"str\"".to_string();
        self.prev_non_ws_byte = Some(b'"');
    }
}

fn can_start_js_regex(prev_token: &str, is_jsx: bool, prev_byte: Option<u8>) -> bool {
    if is_jsx && prev_byte == Some(b'<') {
        return false;
    }
    if prev_token.is_empty() {
        return true;
    }
    matches!(
        prev_token,
        "(" | "["
            | "{"
            | ","
            | ";"
            | ":"
            | "?"
            | "!"
            | "~"
            | "="
            | "+"
            | "-"
            | "*"
            | "%"
            | "&"
            | "|"
            | "^"
            | "<"
            | ">"
            | "=>"
            | "return"
            | "throw"
            | "case"
            | "delete"
            | "void"
            | "typeof"
            | "in"
            | "instanceof"
            | "new"
            | "of"
            | "yield"
            | "await"
            | "else"
            | "do"
    )
}

fn can_start_jsx_tag(prev_token: &str, prev_byte: Option<u8>) -> bool {
    if prev_token.is_empty() {
        return true;
    }
    if matches!(
        prev_token,
        "return"
            | "throw"
            | "case"
            | "yield"
            | "await"
            | "else"
            | "do"
            | "default"
            | "export"
            | "=>"
    ) {
        return true;
    }
    matches!(
        prev_byte,
        Some(
            b'(' | b'['
                | b'{'
                | b','
                | b';'
                | b':'
                | b'?'
                | b'!'
                | b'='
                | b'>'
                | b'&'
                | b'|'
                | b'^'
                | b'+'
                | b'-'
        )
    )
}

fn is_valid_jsx_open_tag(bytes: &[u8], start: usize, reject_generic_call_after_gt: bool) -> bool {
    if bytes.get(start) != Some(&b'<') {
        return false;
    }
    if bytes.get(start + 1) == Some(&b'>') {
        return true;
    }
    let Some(&first) = bytes.get(start + 1) else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    let mut i = start + 2;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'-' | b':'))
    {
        i += 1;
    }
    let mut has_attributes = false;
    let mut brace_depth = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if brace_depth > 0 {
            match b {
                b'"' | b'\'' | b'`' => quote = Some(b),
                b'{' => brace_depth += 1,
                b'}' => brace_depth -= 1,
                _ => {}
            }
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"extends")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && bytes
                .get(i + 7)
                .is_none_or(|n| !(n.is_ascii_alphanumeric() || *n == b'_'))
        {
            return false;
        }
        match b {
            b'>' => {
                if reject_generic_call_after_gt
                    && !has_attributes
                    && is_generic_arrow_sig_after_gt(bytes, i)
                {
                    return false;
                }
                return true;
            }
            b'/' if bytes.get(i + 1) == Some(&b'>') => return true,
            b',' | b';' => return false,
            b'"' | b'\'' => {
                has_attributes = true;
                quote = Some(b);
            }
            b'{' => {
                has_attributes = true;
                brace_depth += 1;
            }
            _ => {
                has_attributes = true;
            }
        }
        i += 1;
    }
    false
}

fn is_generic_arrow_sig_after_gt(bytes: &[u8], gt_pos: usize) -> bool {
    let mut i = gt_pos + 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'(') {
        return false;
    }
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let mut after = i + 1;
                    while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        after += 1;
                    }
                    return bytes[after..].starts_with(b"=>");
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn classify_line_comment(language: Language, raw: &str) -> (CommentKind, String) {
    if matches!(language, Language::Python) {
        let body = raw.strip_prefix('#').unwrap_or(raw).trim();
        return (CommentKind::Line, body.to_string());
    }
    let supports_triple_doc = matches!(language, Language::Rust | Language::Swift);
    if supports_triple_doc && raw.starts_with("///") && !raw.starts_with("////") {
        return (CommentKind::DocLine, raw[3..].trim().to_string());
    }
    if matches!(language, Language::Rust) && raw.starts_with("//!") {
        return (CommentKind::InnerDocLine, raw[3..].trim().to_string());
    }
    let body = raw.strip_prefix("//").unwrap_or(raw).trim();
    (CommentKind::Line, body.to_string())
}

fn classify_block_comment(language: Language, raw: &str) -> (CommentKind, String) {
    let inner = raw
        .strip_prefix("/*")
        .and_then(|s| s.strip_suffix("*/"))
        .unwrap_or("");
    let kind = if raw == "/**/" {
        CommentKind::Block
    } else if raw.starts_with("/**") && !raw.starts_with("/***") {
        CommentKind::DocBlock
    } else if matches!(language, Language::Rust) && raw.starts_with("/*!") {
        CommentKind::InnerDocBlock
    } else {
        CommentKind::Block
    };

    let stripped_head = match kind {
        CommentKind::DocBlock => inner.strip_prefix('*').unwrap_or(inner),
        CommentKind::InnerDocBlock => inner.strip_prefix('!').unwrap_or(inner),
        _ => inner,
    };
    let cleaned = stripped_head
        .split('\n')
        .map(|line| {
            let trimmed = line.trim();
            trimmed.strip_prefix('*').map_or(trimmed, str::trim)
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (kind, cleaned)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok<'a> {
    Ident(&'a str, usize),
    Arrow(usize),
    FatArrow(usize),
    Punct(u8, usize),
    Newline(usize),
}

fn tokenize_code(code: &str) -> Vec<Tok<'_>> {
    let bytes = code.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            tokens.push(Tok::Newline(i));
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Tok::Ident(&code[start..i], start));
            continue;
        }
        if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
            tokens.push(Tok::FatArrow(i));
            i += 2;
            continue;
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'>') {
            tokens.push(Tok::Arrow(i));
            i += 2;
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Tok::Ident(&code[start..i], start));
            continue;
        }
        if b.is_ascii_punctuation() {
            tokens.push(Tok::Punct(b, i));
            i += 1;
            continue;
        }
        let ch_len = code[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    tokens
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingDecl {
    None,
    Body,
    KotlinFunAfterEq,
    Container(ContainerKind),
    RustImpl {
        saw_for: bool,
        saw_where: bool,
        angle_depth: usize,
    },
    SwiftVar,
    TsClassMethodCandidate,
}

struct ScopeFrame {
    open_offset: usize,
    is_body: bool,
    container_kind: Option<ContainerKind>,
    test_attr_start: Option<usize>,
}

fn analyze_scopes(
    language: Language,
    code_no_strings: &str,
) -> (Vec<ByteRange>, Vec<ContainerSpan>, Vec<ByteRange>) {
    if matches!(language, Language::Python) {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let tokens = tokenize_code(code_no_strings);
    let mut body_ranges = Vec::new();
    let mut containers = Vec::new();
    let mut test_ranges = Vec::new();

    let mut stack: Vec<ScopeFrame> = Vec::new();
    let mut pending_stack: Vec<PendingDecl> = vec![PendingDecl::None];
    let mut pending_pub = false;
    let mut pending_test_attr: Option<usize> = None;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut ts_method_paren_open = false;
    let mut rust_closure_pipe_open = false;
    let mut idx = 0usize;

    while idx < tokens.len() {
        let tok = &tokens[idx];

        if matches!(language, Language::Rust)
            && matches!(tok, Tok::Punct(b'#', _))
            && paren_depth == 0
            && bracket_depth == 0
            && let Some((is_test_attr, attr_start, next_idx)) = parse_rust_attribute(&tokens, idx)
        {
            if is_test_attr && pending_test_attr.is_none() {
                pending_test_attr = Some(attr_start);
            }
            idx = next_idx;
            continue;
        }

        match *tok {
            Tok::Newline(_) => {
                if paren_depth == 0
                    && matches!(pending_stack.last(), Some(PendingDecl::KotlinFunAfterEq))
                {
                    let prev_continues =
                        previous_non_newline(&tokens, idx).is_some_and(is_kotlin_expr_continuation);
                    if !prev_continues && let Some(top) = pending_stack.last_mut() {
                        *top = PendingDecl::None;
                    }
                }
                idx += 1;
                continue;
            }
            Tok::Punct(b'(', _) => {
                if matches!(language, Language::TsJs { .. })
                    && paren_depth == 0
                    && in_ts_class_container(&stack)
                    && matches!(pending_stack.last(), Some(PendingDecl::None))
                    && previous_non_newline(&tokens, idx)
                        .is_some_and(|t| matches!(t, Tok::Ident(_, _) | Tok::Punct(b'>', _)))
                {
                    ts_method_paren_open = true;
                }
                paren_depth += 1;
                pending_stack.push(PendingDecl::None);
                idx += 1;
                continue;
            }
            Tok::Punct(b')', _) => {
                paren_depth = paren_depth.saturating_sub(1);
                if pending_stack.len() > 1 {
                    pending_stack.pop();
                }
                if paren_depth == 0 && ts_method_paren_open {
                    ts_method_paren_open = false;
                    if let Some(top) = pending_stack.last_mut() {
                        *top = PendingDecl::TsClassMethodCandidate;
                    }
                }
                idx += 1;
                continue;
            }
            Tok::Punct(b'[', _) => {
                bracket_depth += 1;
                idx += 1;
                continue;
            }
            Tok::Punct(b']', _) => {
                bracket_depth = bracket_depth.saturating_sub(1);
                idx += 1;
                continue;
            }
            Tok::Punct(b'{', offset) => {
                let already_in_body = stack.iter().any(|f| f.is_body);
                let current_pending = pending_stack.last().copied().unwrap_or(PendingDecl::None);
                let frame = if already_in_body {
                    ScopeFrame {
                        open_offset: offset,
                        is_body: false,
                        container_kind: None,
                        test_attr_start: pending_test_attr.take(),
                    }
                } else {
                    match current_pending {
                        PendingDecl::Body
                        | PendingDecl::KotlinFunAfterEq
                        | PendingDecl::SwiftVar
                        | PendingDecl::TsClassMethodCandidate => ScopeFrame {
                            open_offset: offset,
                            is_body: true,
                            container_kind: None,
                            test_attr_start: pending_test_attr.take(),
                        },
                        PendingDecl::Container(kind) => ScopeFrame {
                            open_offset: offset,
                            is_body: false,
                            container_kind: Some(kind),
                            test_attr_start: pending_test_attr.take(),
                        },
                        PendingDecl::RustImpl { saw_for, .. } => ScopeFrame {
                            open_offset: offset,
                            is_body: false,
                            container_kind: Some(if saw_for {
                                ContainerKind::TraitImpl
                            } else {
                                ContainerKind::Other
                            }),
                            test_attr_start: pending_test_attr.take(),
                        },
                        PendingDecl::None => {
                            let is_trailing_closure =
                                matches!(language, Language::Kotlin | Language::Swift);
                            ScopeFrame {
                                open_offset: offset,
                                is_body: is_trailing_closure,
                                container_kind: if is_trailing_closure {
                                    None
                                } else {
                                    Some(ContainerKind::Other)
                                },
                                test_attr_start: pending_test_attr.take(),
                            }
                        }
                    }
                };
                stack.push(frame);
                if let Some(top) = pending_stack.last_mut() {
                    *top = PendingDecl::None;
                }
                if paren_depth == 0 {
                    pending_pub = false;
                    rust_closure_pipe_open = false;
                }
                idx += 1;
                continue;
            }
            Tok::Punct(b'}', offset) => {
                if let Some(frame) = stack.pop() {
                    if frame.is_body {
                        body_ranges.push(ByteRange {
                            start: frame.open_offset + 1,
                            end: offset,
                        });
                    }
                    if let Some(kind) = frame.container_kind {
                        containers.push(ContainerSpan {
                            kind,
                            range: ByteRange {
                                start: frame.open_offset + 1,
                                end: offset,
                            },
                        });
                    }
                    if let Some(attr_start) = frame.test_attr_start {
                        test_ranges.push(ByteRange {
                            start: attr_start,
                            end: offset + 1,
                        });
                    }
                }
                if let Some(top) = pending_stack.last_mut() {
                    *top = PendingDecl::None;
                }
                if paren_depth == 0 {
                    pending_pub = false;
                    rust_closure_pipe_open = false;
                }
                idx += 1;
                continue;
            }
            Tok::Punct(b';', _) if paren_depth == 0 && bracket_depth == 0 => {
                if let Some(top) = pending_stack.last_mut() {
                    *top = PendingDecl::None;
                }
                pending_pub = false;
                pending_test_attr = None;
                rust_closure_pipe_open = false;
                idx += 1;
                continue;
            }
            Tok::Punct(b',', _)
                if matches!(language, Language::TsJs { .. })
                    && matches!(pending_stack.last(), Some(PendingDecl::Body)) =>
            {
                if let Some(top) = pending_stack.last_mut() {
                    *top = PendingDecl::None;
                }
                idx += 1;
                continue;
            }
            _ => {}
        }

        if matches!(language, Language::TsJs { .. }) && bracket_depth == 0 {
            if let Some(top) = pending_stack.last_mut() {
                update_ts_pending(&tokens, idx, paren_depth, top);
            }
            idx += 1;
            continue;
        }

        if paren_depth > 0 || bracket_depth > 0 {
            idx += 1;
            continue;
        }

        if let Some(top) = pending_stack.last_mut() {
            match language {
                Language::Rust => {
                    update_rust_pending(
                        &tokens,
                        idx,
                        top,
                        &mut pending_pub,
                        &mut rust_closure_pipe_open,
                    );
                }
                Language::TsJs { .. } => {}
                Language::Kotlin => {
                    update_kotlin_pending(&tokens, idx, top);
                }
                Language::Swift => {
                    update_swift_pending(&tokens, idx, top);
                }
                Language::Python => {}
            }
        }

        idx += 1;
    }

    (body_ranges, containers, test_ranges)
}

fn update_rust_pending(
    tokens: &[Tok<'_>],
    idx: usize,
    pending: &mut PendingDecl,
    pending_pub: &mut bool,
    closure_pipe_open: &mut bool,
) {
    if let PendingDecl::RustImpl {
        saw_for,
        saw_where,
        angle_depth,
    } = pending
    {
        match tokens[idx] {
            Tok::Punct(b'<', _) => *angle_depth += 1,
            Tok::Punct(b'>', _) => *angle_depth = angle_depth.saturating_sub(1),
            Tok::Ident("where", _) if *angle_depth == 0 => *saw_where = true,
            Tok::Ident("for", _) if *angle_depth == 0 && !*saw_where => {
                let is_hrtb = matches!(next_non_newline(tokens, idx), Some(Tok::Punct(b'<', _)));
                if !is_hrtb {
                    *saw_for = true;
                }
            }
            _ => {}
        }
        return;
    }

    match tokens[idx] {
        Tok::Ident("pub", _) => {
            let is_restricted = matches!(next_non_newline(tokens, idx), Some(Tok::Punct(b'(', _)));
            *pending_pub = !is_restricted;
        }
        Tok::Ident("enum", _) => {
            *pending = PendingDecl::Container(if *pending_pub {
                ContainerKind::PubEnum
            } else {
                ContainerKind::Other
            });
            *pending_pub = false;
        }
        Tok::Ident("trait", _) => {
            *pending = PendingDecl::Container(if *pending_pub {
                ContainerKind::PubTrait
            } else {
                ContainerKind::Other
            });
            *pending_pub = false;
        }
        Tok::Ident("impl", _) => {
            *pending = PendingDecl::RustImpl {
                saw_for: false,
                saw_where: false,
                angle_depth: 0,
            };
            *pending_pub = false;
        }
        Tok::Ident("mod", _) => {
            *pending = PendingDecl::Container(if *pending_pub {
                ContainerKind::PubMod
            } else {
                ContainerKind::PrivateMod
            });
            *pending_pub = false;
        }
        Tok::Ident("struct", _) | Tok::Ident("union", _) => {
            *pending = PendingDecl::Container(ContainerKind::Other);
            *pending_pub = false;
        }
        Tok::Ident("fn", _) => {
            *pending = PendingDecl::Body;
            *pending_pub = false;
        }
        Tok::Punct(b'|', _) => {
            if matches!(next_non_newline(tokens, idx), Some(Tok::Punct(b'|', _))) {
                *pending = PendingDecl::Body;
            } else if *closure_pipe_open {
                *closure_pipe_open = false;
                *pending = PendingDecl::Body;
            } else {
                *closure_pipe_open = true;
            }
        }
        Tok::Ident("const", _) | Tok::Ident("static", _) => {
            if !matches!(next_non_newline(tokens, idx), Some(Tok::Ident("fn", _))) {
                *pending_pub = false;
            }
        }
        Tok::Ident("async", _) | Tok::Ident("unsafe", _) | Tok::Ident("extern", _) => {}
        _ => {}
    }
}

fn update_ts_pending(
    tokens: &[Tok<'_>],
    idx: usize,
    paren_depth: usize,
    pending: &mut PendingDecl,
) {
    match tokens[idx] {
        Tok::Ident("class", _)
        | Tok::Ident("interface", _)
        | Tok::Ident("enum", _)
        | Tok::Ident("namespace", _)
            if paren_depth == 0 =>
        {
            *pending = PendingDecl::Container(ContainerKind::Class);
        }
        Tok::Ident("function", _)
        | Tok::Ident("constructor", _)
        | Tok::Ident("get", _)
        | Tok::Ident("set", _) => {
            *pending = PendingDecl::Body;
        }
        Tok::FatArrow(_) => {
            *pending = PendingDecl::Body;
        }
        Tok::Punct(b'=', _)
            if !matches!(next_non_newline(tokens, idx), Some(Tok::Punct(b'=', _)))
                && matches!(*pending, PendingDecl::TsClassMethodCandidate) =>
        {
            *pending = PendingDecl::None;
        }
        _ => {}
    }
}

fn update_kotlin_pending(tokens: &[Tok<'_>], idx: usize, pending: &mut PendingDecl) {
    match tokens[idx] {
        Tok::Ident("class", _) | Tok::Ident("interface", _) | Tok::Ident("object", _) => {
            *pending = PendingDecl::Container(ContainerKind::Class);
        }
        Tok::Ident("fun", _) | Tok::Ident("init", _) | Tok::Ident("constructor", _) => {
            *pending = PendingDecl::Body;
        }
        Tok::Ident("get", _) | Tok::Ident("set", _) => {
            if matches!(next_non_newline(tokens, idx), Some(Tok::Punct(b'(', _))) {
                *pending = PendingDecl::Body;
            }
        }
        Tok::Ident("val", _)
        | Tok::Ident("var", _)
        | Tok::Ident("package", _)
        | Tok::Ident("import", _)
        | Tok::Ident("typealias", _) => {
            if matches!(*pending, PendingDecl::KotlinFunAfterEq) {
                *pending = PendingDecl::None;
            }
        }
        Tok::Punct(b'=', _) => {
            let is_eq_eq = matches!(next_non_newline(tokens, idx), Some(Tok::Punct(b'=', _)))
                || matches!(
                    previous_non_newline(tokens, idx),
                    Some(Tok::Punct(b'=' | b'!' | b'<' | b'>', _))
                );
            if !is_eq_eq && matches!(*pending, PendingDecl::Body) {
                *pending = PendingDecl::KotlinFunAfterEq;
            }
        }
        _ => {}
    }
}

fn update_swift_pending(tokens: &[Tok<'_>], idx: usize, pending: &mut PendingDecl) {
    match tokens[idx] {
        Tok::Ident("class", _)
        | Tok::Ident("struct", _)
        | Tok::Ident("enum", _)
        | Tok::Ident("protocol", _)
        | Tok::Ident("extension", _)
        | Tok::Ident("actor", _) => {
            *pending = PendingDecl::Container(ContainerKind::Class);
        }
        Tok::Ident("func", _)
        | Tok::Ident("init", _)
        | Tok::Ident("deinit", _)
        | Tok::Ident("subscript", _)
        | Tok::Ident("get", _)
        | Tok::Ident("set", _)
        | Tok::Ident("willSet", _)
        | Tok::Ident("didSet", _) => {
            *pending = PendingDecl::Body;
        }
        Tok::Ident("var", _) => {
            *pending = PendingDecl::SwiftVar;
        }
        Tok::Punct(b'=', _) if matches!(*pending, PendingDecl::SwiftVar) => {
            *pending = PendingDecl::None;
        }
        _ => {}
    }
}

fn in_ts_class_container(stack: &[ScopeFrame]) -> bool {
    stack
        .last()
        .is_some_and(|frame| frame.container_kind == Some(ContainerKind::Class))
}

fn parse_rust_attribute(tokens: &[Tok<'_>], start_idx: usize) -> Option<(bool, usize, usize)> {
    let Tok::Punct(b'#', attr_start) = tokens[start_idx] else {
        return None;
    };
    let mut i = start_idx + 1;
    let is_inner = matches!(tokens.get(i), Some(Tok::Punct(b'!', _)));
    if is_inner {
        i += 1;
    }
    if !matches!(tokens.get(i), Some(Tok::Punct(b'[', _))) {
        return None;
    }
    let inner_start = i + 1;
    let mut depth = 1usize;
    i += 1;
    while i < tokens.len() && depth > 0 {
        match tokens[i] {
            Tok::Punct(b'[', _) => depth += 1,
            Tok::Punct(b']', _) => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return None;
    }
    let inner_tokens = &tokens[inner_start..i.saturating_sub(1)];
    let is_test = !is_inner && is_rust_test_attr(inner_tokens);
    Some((is_test, attr_start, i))
}

fn is_rust_test_attr(inner: &[Tok<'_>]) -> bool {
    let compact: Vec<&Tok<'_>> = inner
        .iter()
        .filter(|t| !matches!(t, Tok::Newline(_)))
        .collect();
    if matches!(
        compact.as_slice(),
        [
            Tok::Ident("cfg", _),
            Tok::Punct(b'(', _),
            Tok::Ident("test", _),
            Tok::Punct(b')', _)
        ]
    ) {
        return true;
    }
    if compact.len() >= 6
        && matches!(
            compact[..4],
            [
                Tok::Ident("cfg", _),
                Tok::Punct(b'(', _),
                Tok::Ident("all", _),
                Tok::Punct(b'(', _)
            ]
        )
        && has_top_level_test_ident(&compact[4..])
    {
        return true;
    }
    if matches!(compact.as_slice(), [Tok::Ident("test", _)]) {
        return true;
    }
    if let Some(last) = compact.last()
        && matches!(last, Tok::Ident("test", _))
        && compact.len() >= 3
        && matches!(compact[compact.len() - 2], Tok::Punct(b':', _))
    {
        return true;
    }
    false
}

fn has_top_level_test_ident(tokens: &[&Tok<'_>]) -> bool {
    let mut depth = 0usize;
    for tok in tokens {
        match tok {
            Tok::Punct(b'(', _) => depth += 1,
            Tok::Punct(b')', _) => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            Tok::Ident("test", _) if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn previous_non_newline<'a>(tokens: &'a [Tok<'a>], idx: usize) -> Option<&'a Tok<'a>> {
    let mut i = idx;
    while i > 0 {
        i -= 1;
        if !matches!(tokens[i], Tok::Newline(_)) {
            return Some(&tokens[i]);
        }
    }
    None
}

fn next_non_newline<'a>(tokens: &'a [Tok<'a>], idx: usize) -> Option<&'a Tok<'a>> {
    let mut i = idx + 1;
    while i < tokens.len() {
        if !matches!(tokens[i], Tok::Newline(_)) {
            return Some(&tokens[i]);
        }
        i += 1;
    }
    None
}

fn is_kotlin_expr_continuation(tok: &Tok<'_>) -> bool {
    matches!(
        tok,
        Tok::Punct(
            b'=' | b'+' | b'-' | b'*' | b'/' | b'&' | b'|' | b'?' | b':' | b',' | b'(',
            _
        ) | Tok::Arrow(_)
    )
}
