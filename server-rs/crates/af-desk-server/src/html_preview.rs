use serde::Serialize;

pub const HTML_PREVIEW_SCHEMA: &str = "afdesk.html-preview/1";
pub const MAX_HTML_PREVIEW_BYTES: usize = 524_288;
const MAX_SANITIZE_NODES: usize = 50_000;
const MAX_HTML_PREVIEW_NODES: usize = 256;
const MAX_HTML_PREVIEW_TABLE_ROWS: usize = 200;
const MAX_HTML_PREVIEW_TABLE_COLS: usize = 24;
const MAX_HTML_PREVIEW_LIST_ITEMS: usize = 200;
const MAX_HTML_PREVIEW_CELL_CHARS: usize = 4_000;

const RAWTEXT_DROP_TAGS: &[&str] = &[
    "script", "style", "textarea", "title", "noscript", "iframe", "xmp",
];

const DROP_CONTENT_TAGS: &[&str] = &[
    "script",
    "style",
    "iframe",
    "frame",
    "frameset",
    "object",
    "embed",
    "applet",
    "foreignobject",
    "noscript",
    "template",
    "svg",
    "math",
    "form",
    "input",
    "button",
    "select",
    "textarea",
    "option",
    "base",
    "link",
    "meta",
    "title",
    "audio",
    "video",
    "source",
    "track",
    "canvas",
    "portal",
    "img",
];

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "frame", "hr", "img", "input", "link", "meta", "param",
    "source", "track", "wbr",
];

const ALLOWED_TAGS: &[&str] = &[
    "html",
    "head",
    "body",
    "main",
    "article",
    "section",
    "header",
    "footer",
    "nav",
    "aside",
    "div",
    "span",
    "p",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "pre",
    "code",
    "em",
    "strong",
    "b",
    "i",
    "u",
    "s",
    "small",
    "sub",
    "sup",
    "mark",
    "kbd",
    "samp",
    "var",
    "abbr",
    "cite",
    "q",
    "time",
    "table",
    "caption",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
    "colgroup",
    "col",
    "details",
    "summary",
    "figure",
    "figcaption",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HtmlResultPreview {
    pub schema: &'static str,
    pub supported: bool,
    pub nodes: Vec<HtmlPreviewNode>,
    pub stripped_count: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HtmlPreviewNode {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    Quote {
        text: String,
    },
    Code {
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<String>,
    },
    Table {
        #[serde(skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Divider,
}

impl HtmlResultPreview {
    fn unsupported(reason: &str, stripped_count: usize, truncated: bool) -> Self {
        Self {
            schema: HTML_PREVIEW_SCHEMA,
            supported: false,
            nodes: Vec::new(),
            stripped_count,
            truncated,
            unsupported_reason: Some(reason.to_string()),
        }
    }
}

fn decode_basic_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(rel_semi) = bytes[i + 1..bytes.len().min(i + 14)]
                .iter()
                .position(|&b| b == b';')
        {
            let entity = &input[i + 1..i + 1 + rel_semi];
            let decoded = if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = entity.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                match entity.to_ascii_lowercase().as_str() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "colon" => Some(':'),
                    "tab" => Some('\t'),
                    "newline" => Some('\n'),
                    "nbsp" => Some('\u{00a0}'),
                    _ => None,
                }
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i += rel_semi + 2;
                continue;
            }
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_rawtext_close(input: &str, from: usize, tag_name: &str) -> usize {
    let bytes = input.as_bytes();
    let tag_bytes = tag_name.as_bytes();
    let mut i = from;
    while i + 2 + tag_bytes.len() <= bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'/' {
            let name_start = i + 2;
            let name_end = name_start + tag_bytes.len();
            if bytes[name_start..name_end].eq_ignore_ascii_case(tag_bytes)
                && let Some(&next) = bytes.get(name_end)
                && (next == b'>' || next == b'/' || next.is_ascii_whitespace())
            {
                let mut j = name_end;
                while j < bytes.len() && bytes[j] != b'>' {
                    j += 1;
                }
                return if j < bytes.len() { j + 1 } else { bytes.len() };
            }
        }
        i += 1;
    }
    bytes.len()
}

fn find_declaration_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    let mut bracket_depth = 0usize;
    while i < bytes.len() {
        if quote.is_none() && bytes[i..].starts_with(b"<!--") {
            let after = i + 4;
            i = input[after..]
                .find("-->")
                .map(|pos| after + pos + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => bracket_depth += 1,
                b']' => bracket_depth = bracket_depth.saturating_sub(1),
                b'>' if bracket_depth == 0 => return Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn split_tag_name_and_attrs(raw: &str) -> (&str, &str, bool) {
    let trimmed = raw.trim();
    let self_closing = trimmed.ends_with('/');
    let body = trimmed
        .strip_suffix('/')
        .map(str::trim_end)
        .unwrap_or(trimmed);
    let split_at = body
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '/')
        .unwrap_or(body.len());
    (&body[..split_at], &body[split_at..], self_closing)
}

fn count_disallowed_html_attrs(raw_attrs: &str) -> usize {
    let mut count = 0usize;
    let bytes = raw_attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'/' | b'>')
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = raw_attrs[name_start..i].to_ascii_lowercase();
        if name.starts_with("on")
            || matches!(
                name.as_str(),
                "style"
                    | "src"
                    | "srcset"
                    | "srcdoc"
                    | "href"
                    | "xlink:href"
                    | "action"
                    | "formaction"
                    | "ping"
                    | "background"
                    | "poster"
                    | "data"
                    | "codebase"
                    | "manifest"
                    | "form"
            )
        {
            count += 1;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
            }
        }
    }
    count
}

fn push_preview_text(
    buf: &mut String,
    text: &str,
    preserve_whitespace: bool,
    pending_space: &mut bool,
    truncated: &mut bool,
) {
    if preserve_whitespace {
        *pending_space = false;
        for ch in text.chars() {
            if buf.chars().count() >= MAX_HTML_PREVIEW_CELL_CHARS {
                *truncated = true;
                break;
            }
            buf.push(ch);
        }
        return;
    }
    for ch in text.chars() {
        if ch.is_ascii_whitespace() || ch == '\u{00a0}' {
            if !buf.is_empty() && !buf.ends_with('\n') && !buf.ends_with(' ') {
                *pending_space = true;
            }
            continue;
        }
        if buf.chars().count() >= MAX_HTML_PREVIEW_CELL_CHARS {
            *truncated = true;
            break;
        }
        if *pending_space {
            buf.push(' ');
            *pending_space = false;
        }
        buf.push(ch);
    }
}

fn normalize_preview_text(raw: &str, preserve_whitespace: bool) -> String {
    let trimmed = if preserve_whitespace {
        raw.trim_matches('\r')
    } else {
        raw.trim()
    };
    if trimmed.is_empty() {
        return String::new();
    }
    if preserve_whitespace {
        return trimmed.chars().take(MAX_HTML_PREVIEW_CELL_CHARS).collect();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut saw_newline = false;
    let mut saw_space = false;
    for ch in trimmed.chars() {
        if ch == '\n' {
            if !out.is_empty() && !saw_newline {
                out.push('\n');
            }
            saw_newline = true;
            saw_space = false;
        } else if ch.is_ascii_whitespace() || ch == '\u{00a0}' {
            if !out.is_empty() && !saw_newline {
                saw_space = true;
            }
        } else {
            if saw_space && !saw_newline {
                out.push(' ');
            }
            out.push(ch);
            saw_newline = false;
            saw_space = false;
        }
    }
    out.trim()
        .chars()
        .take(MAX_HTML_PREVIEW_CELL_CHARS)
        .collect()
}

struct HtmlTableDraft {
    depth: usize,
    caption: Option<String>,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    in_thead: bool,
    in_caption: bool,
    in_row: bool,
    current_row: Vec<String>,
    current_row_all_th: bool,
    current_cell_is_th: bool,
    in_cell: bool,
    cell_buf: String,
    caption_buf: String,
    cell_pending_space: bool,
    caption_pending_space: bool,
}

impl HtmlTableDraft {
    fn new() -> Self {
        Self {
            depth: 1,
            caption: None,
            headers: Vec::new(),
            rows: Vec::new(),
            in_thead: false,
            in_caption: false,
            in_row: false,
            current_row: Vec::new(),
            current_row_all_th: true,
            current_cell_is_th: false,
            in_cell: false,
            cell_buf: String::new(),
            caption_buf: String::new(),
            cell_pending_space: false,
            caption_pending_space: false,
        }
    }

    fn finish_cell(&mut self, truncated: &mut bool) {
        if !self.in_cell {
            return;
        }
        self.in_cell = false;
        self.cell_pending_space = false;
        if self.current_row.len() < MAX_HTML_PREVIEW_TABLE_COLS {
            let text = normalize_preview_text(&self.cell_buf, false);
            if !self.current_cell_is_th {
                self.current_row_all_th = false;
            }
            self.current_row.push(text);
        } else {
            *truncated = true;
        }
        self.cell_buf.clear();
    }

    fn finish_row(&mut self, truncated: &mut bool) {
        self.finish_cell(truncated);
        if !self.in_row {
            return;
        }
        self.in_row = false;
        if self.current_row.is_empty() || self.current_row.iter().all(|c| c.is_empty()) {
            self.current_row.clear();
            return;
        }
        let promote_header = self.headers.is_empty() && (self.in_thead || self.current_row_all_th);
        if promote_header {
            self.headers = std::mem::take(&mut self.current_row);
        } else if self.rows.len() < MAX_HTML_PREVIEW_TABLE_ROWS {
            self.rows.push(std::mem::take(&mut self.current_row));
        } else {
            *truncated = true;
            self.current_row.clear();
        }
    }

    fn finish_caption(&mut self) {
        if !self.in_caption {
            return;
        }
        self.in_caption = false;
        self.caption_pending_space = false;
        let text = normalize_preview_text(&self.caption_buf, false);
        if !text.is_empty() && self.caption.is_none() {
            self.caption = Some(text);
        }
        self.caption_buf.clear();
    }

    fn into_node(mut self, truncated: &mut bool) -> Option<HtmlPreviewNode> {
        self.finish_caption();
        self.finish_row(truncated);
        if self.headers.is_empty() && self.rows.is_empty() {
            return None;
        }
        Some(HtmlPreviewNode::Table {
            caption: self.caption,
            headers: self.headers,
            rows: self.rows,
        })
    }
}

struct HtmlListDraft {
    ordered: bool,
    depth: usize,
    items: Vec<String>,
    in_item: bool,
    item_buf: String,
    item_pending_space: bool,
}

impl HtmlListDraft {
    fn new(ordered: bool) -> Self {
        Self {
            ordered,
            depth: 1,
            items: Vec::new(),
            in_item: false,
            item_buf: String::new(),
            item_pending_space: false,
        }
    }

    fn finish_item(&mut self, truncated: &mut bool) {
        if !self.in_item {
            return;
        }
        self.in_item = false;
        self.item_pending_space = false;
        let text = normalize_preview_text(&self.item_buf, false);
        if !text.is_empty() {
            if self.items.len() < MAX_HTML_PREVIEW_LIST_ITEMS {
                self.items.push(text);
            } else {
                *truncated = true;
            }
        }
        self.item_buf.clear();
    }

    fn into_node(mut self, truncated: &mut bool) -> Option<HtmlPreviewNode> {
        self.finish_item(truncated);
        if self.items.is_empty() {
            return None;
        }
        Some(HtmlPreviewNode::List {
            ordered: self.ordered,
            items: self.items,
        })
    }
}

enum HtmlActiveBlock {
    Heading(u8),
    Paragraph,
    Quote,
    Code,
}

fn is_block_container(tag: &str) -> bool {
    matches!(
        tag,
        "div"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "main"
            | "aside"
            | "figure"
            | "figcaption"
            | "details"
            | "summary"
            | "dl"
            | "dt"
            | "dd"
    )
}

pub fn build_html_result_preview(input: &str) -> HtmlResultPreview {
    if input.len() > MAX_HTML_PREVIEW_BYTES {
        return HtmlResultPreview::unsupported("html_too_large", 0, true);
    }

    let mut nodes: Vec<HtmlPreviewNode> = Vec::new();
    let mut stripped_count = 0usize;
    let mut truncated = false;
    let mut drop_stack: Vec<String> = Vec::new();
    let mut table_draft: Option<HtmlTableDraft> = None;
    let mut list_draft: Option<HtmlListDraft> = None;
    let mut active_block: Option<HtmlActiveBlock> = None;
    let mut text_buf = String::new();
    let mut text_pending_space = false;
    let mut scanned = 0usize;
    let mut i = 0usize;

    let push_node = |list: &mut Vec<HtmlPreviewNode>, node: HtmlPreviewNode, trunc: &mut bool| {
        if list.len() < MAX_HTML_PREVIEW_NODES {
            list.push(node);
        } else {
            *trunc = true;
        }
    };

    let flush_text_block = |list: &mut Vec<HtmlPreviewNode>,
                            block: &mut Option<HtmlActiveBlock>,
                            buf: &mut String,
                            pending: &mut bool,
                            trunc: &mut bool| {
        *pending = false;
        let Some(kind) = block.take() else {
            let text = normalize_preview_text(buf, false);
            buf.clear();
            if !text.is_empty() {
                if list.len() < MAX_HTML_PREVIEW_NODES {
                    list.push(HtmlPreviewNode::Paragraph { text });
                } else {
                    *trunc = true;
                }
            }
            return;
        };
        let preserve = matches!(kind, HtmlActiveBlock::Code);
        let text = normalize_preview_text(buf, preserve);
        buf.clear();
        if text.is_empty() {
            return;
        }
        if list.len() >= MAX_HTML_PREVIEW_NODES {
            *trunc = true;
            return;
        }
        let node = match kind {
            HtmlActiveBlock::Heading(level) => HtmlPreviewNode::Heading { level, text },
            HtmlActiveBlock::Paragraph => HtmlPreviewNode::Paragraph { text },
            HtmlActiveBlock::Quote => HtmlPreviewNode::Quote { text },
            HtmlActiveBlock::Code => HtmlPreviewNode::Code { text },
        };
        list.push(node);
    };

    let append_text = |raw: &str,
                       table: &mut Option<HtmlTableDraft>,
                       list_item: &mut Option<HtmlListDraft>,
                       active: &Option<HtmlActiveBlock>,
                       buf: &mut String,
                       pending: &mut bool,
                       trunc: &mut bool| {
        let decoded = decode_basic_html_entities(raw);
        if let Some(t) = table.as_mut() {
            if t.in_caption {
                push_preview_text(
                    &mut t.caption_buf,
                    &decoded,
                    false,
                    &mut t.caption_pending_space,
                    trunc,
                );
            } else if t.in_cell {
                push_preview_text(
                    &mut t.cell_buf,
                    &decoded,
                    false,
                    &mut t.cell_pending_space,
                    trunc,
                );
            }
            return;
        }
        if let Some(l) = list_item.as_mut() {
            if l.in_item {
                push_preview_text(
                    &mut l.item_buf,
                    &decoded,
                    false,
                    &mut l.item_pending_space,
                    trunc,
                );
            }
            return;
        }
        let preserve = matches!(active, Some(HtmlActiveBlock::Code));
        push_preview_text(buf, &decoded, preserve, pending, trunc);
    };

    let mark_nested_break = |table: &mut Option<HtmlTableDraft>,
                             list_item: &mut Option<HtmlListDraft>| {
        if let Some(t) = table.as_mut() {
            if t.in_cell
                && !t.cell_buf.is_empty()
                && !t.cell_buf.ends_with('\n')
                && !t.cell_buf.ends_with(' ')
            {
                t.cell_pending_space = true;
            } else if t.in_caption
                && !t.caption_buf.is_empty()
                && !t.caption_buf.ends_with('\n')
                && !t.caption_buf.ends_with(' ')
            {
                t.caption_pending_space = true;
            }
        } else if let Some(l) = list_item.as_mut()
            && l.in_item
            && !l.item_buf.is_empty()
            && !l.item_buf.ends_with('\n')
            && !l.item_buf.ends_with(' ')
        {
            l.item_pending_space = true;
        }
    };

    while i < input.len() {
        let Some(rel_lt) = input[i..].find('<') else {
            if drop_stack.is_empty() {
                append_text(
                    &input[i..],
                    &mut table_draft,
                    &mut list_draft,
                    &active_block,
                    &mut text_buf,
                    &mut text_pending_space,
                    &mut truncated,
                );
            }
            break;
        };
        let lt = i + rel_lt;
        if lt > i && drop_stack.is_empty() {
            append_text(
                &input[i..lt],
                &mut table_draft,
                &mut list_draft,
                &active_block,
                &mut text_buf,
                &mut text_pending_space,
                &mut truncated,
            );
        }
        if let Some(&next_byte) = input.as_bytes().get(lt + 1)
            && !(next_byte.is_ascii_alphabetic() || matches!(next_byte, b'/' | b'!' | b'?'))
        {
            if drop_stack.is_empty() {
                append_text(
                    "<",
                    &mut table_draft,
                    &mut list_draft,
                    &active_block,
                    &mut text_buf,
                    &mut text_pending_space,
                    &mut truncated,
                );
            }
            i = lt + 1;
            continue;
        }
        scanned += 1;
        if scanned > MAX_SANITIZE_NODES {
            return HtmlResultPreview::unsupported("html_too_large", stripped_count, true);
        }
        if input[lt..].starts_with("<!--") {
            let after = lt + 4;
            i = input[after..]
                .find("-->")
                .map(|pos| after + pos + 3)
                .unwrap_or(input.len());
            continue;
        }
        if input[lt..].starts_with("<?") {
            let after = lt + 2;
            i = input[after..]
                .find("?>")
                .map(|pos| after + pos + 2)
                .unwrap_or(input.len());
            continue;
        }
        if input[lt..].starts_with("<![CDATA[") {
            let after = lt + 9;
            i = input[after..]
                .find("]]>")
                .map(|pos| after + pos + 3)
                .unwrap_or(input.len());
            continue;
        }
        if input[lt..].starts_with("<!") {
            let after = lt + 2;
            i = find_declaration_end(input, after)
                .map(|pos| pos + 1)
                .unwrap_or(input.len());
            continue;
        }
        let Some(gt) = find_tag_end(input, lt + 1) else {
            if drop_stack.is_empty() {
                append_text(
                    &input[lt..],
                    &mut table_draft,
                    &mut list_draft,
                    &active_block,
                    &mut text_buf,
                    &mut text_pending_space,
                    &mut truncated,
                );
            }
            break;
        };
        let inner = &input[lt + 1..gt];
        i = gt + 1;
        if let Some(close_raw) = inner.strip_prefix('/') {
            let close_name = close_raw
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(top) = drop_stack.last() {
                if *top == close_name {
                    drop_stack.pop();
                }
                continue;
            }
            match close_name.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "blockquote" | "pre" => {
                    if table_draft.is_none() && list_draft.is_none() {
                        flush_text_block(
                            &mut nodes,
                            &mut active_block,
                            &mut text_buf,
                            &mut text_pending_space,
                            &mut truncated,
                        );
                    } else {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                "caption" => {
                    if let Some(t) = table_draft.as_mut() {
                        if t.depth == 1 {
                            t.finish_caption();
                        } else {
                            mark_nested_break(&mut table_draft, &mut list_draft);
                        }
                    } else if list_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                "thead" => {
                    if let Some(t) = table_draft.as_mut()
                        && t.depth == 1
                    {
                        t.finish_row(&mut truncated);
                        t.in_thead = false;
                    }
                }
                "th" | "td" => {
                    if let Some(t) = table_draft.as_mut() {
                        if t.depth == 1 {
                            t.finish_cell(&mut truncated);
                        } else {
                            mark_nested_break(&mut table_draft, &mut list_draft);
                        }
                    } else if list_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                "tr" => {
                    if let Some(t) = table_draft.as_mut() {
                        if t.depth == 1 {
                            t.finish_row(&mut truncated);
                        } else {
                            mark_nested_break(&mut table_draft, &mut list_draft);
                        }
                    } else if list_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                "table" => {
                    if let Some(t) = table_draft.as_mut() {
                        t.depth = t.depth.saturating_sub(1);
                        if t.depth == 0
                            && let Some(finished) = table_draft.take()
                            && let Some(node) = finished.into_node(&mut truncated)
                        {
                            push_node(&mut nodes, node, &mut truncated);
                        } else {
                            mark_nested_break(&mut table_draft, &mut list_draft);
                        }
                    } else if list_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                "li" => {
                    if let Some(l) = list_draft.as_mut() {
                        l.finish_item(&mut truncated);
                    } else if table_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                "ul" | "ol" => {
                    if let Some(l) = list_draft.as_mut() {
                        l.finish_item(&mut truncated);
                        l.depth = l.depth.saturating_sub(1);
                        if l.depth == 0
                            && let Some(finished) = list_draft.take()
                            && let Some(node) = finished.into_node(&mut truncated)
                        {
                            push_node(&mut nodes, node, &mut truncated);
                        }
                    } else if table_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                tag if is_block_container(tag) => {
                    if table_draft.is_none()
                        && list_draft.is_none()
                        && (active_block.is_some() || !text_buf.trim().is_empty())
                    {
                        flush_text_block(
                            &mut nodes,
                            &mut active_block,
                            &mut text_buf,
                            &mut text_pending_space,
                            &mut truncated,
                        );
                    } else if table_draft.is_some() || list_draft.is_some() {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                }
                _ => {}
            }
            continue;
        }
        let (raw_name, raw_attrs, self_closing) = split_tag_name_and_attrs(inner);
        let tag_name = raw_name.to_ascii_lowercase();
        if tag_name.is_empty()
            || !tag_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b':' || b == b'_')
        {
            continue;
        }
        let is_html_foreign_root = matches!(tag_name.as_str(), "svg" | "math");
        let effective_self_closing = self_closing && is_html_foreign_root;
        if RAWTEXT_DROP_TAGS.contains(&tag_name.as_str()) {
            if drop_stack.is_empty() {
                stripped_count += 1;
            }
            let foreign_self_closing = self_closing
                && drop_stack
                    .last()
                    .is_some_and(|top| matches!(top.as_str(), "svg" | "math"));
            if !foreign_self_closing {
                i = find_rawtext_close(input, i, &tag_name);
            }
            continue;
        }
        if !drop_stack.is_empty() {
            if !effective_self_closing
                && !VOID_TAGS.contains(&tag_name.as_str())
                && drop_stack.last().is_some_and(|top| *top == tag_name)
            {
                drop_stack.push(tag_name);
            }
            continue;
        }
        if DROP_CONTENT_TAGS.contains(&tag_name.as_str()) {
            stripped_count += 1;
            if !effective_self_closing && !VOID_TAGS.contains(&tag_name.as_str()) {
                drop_stack.push(tag_name);
            }
            continue;
        }
        if tag_name == "a" {
            stripped_count += count_disallowed_html_attrs(raw_attrs);
            continue;
        }
        if !ALLOWED_TAGS.contains(&tag_name.as_str()) {
            stripped_count += 1;
            continue;
        }
        stripped_count += count_disallowed_html_attrs(raw_attrs);
        match tag_name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if table_draft.is_none() && list_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    let level = tag_name.as_bytes()[1].saturating_sub(b'0').clamp(1, 6);
                    active_block = Some(HtmlActiveBlock::Heading(level));
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "p" => {
                if table_draft.is_none() && list_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    active_block = Some(HtmlActiveBlock::Paragraph);
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "blockquote" => {
                if table_draft.is_none() && list_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    active_block = Some(HtmlActiveBlock::Quote);
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "pre" => {
                if table_draft.is_none() && list_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    active_block = Some(HtmlActiveBlock::Code);
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "hr" => {
                if table_draft.is_none() && list_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    push_node(&mut nodes, HtmlPreviewNode::Divider, &mut truncated);
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "br" => {
                if let Some(t) = table_draft.as_mut() {
                    if t.in_cell {
                        t.cell_buf.push('\n');
                        t.cell_pending_space = false;
                    }
                } else if let Some(l) = list_draft.as_mut() {
                    if l.in_item {
                        l.item_buf.push('\n');
                        l.item_pending_space = false;
                    }
                } else {
                    text_buf.push('\n');
                    text_pending_space = false;
                }
            }
            "table" => {
                if let Some(t) = table_draft.as_mut() {
                    t.depth += 1;
                    mark_nested_break(&mut table_draft, &mut list_draft);
                } else if list_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    table_draft = Some(HtmlTableDraft::new());
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "caption" => {
                if let Some(t) = table_draft.as_mut()
                    && t.depth == 1
                {
                    t.finish_caption();
                    t.in_caption = true;
                } else if table_draft.is_some() || list_draft.is_some() {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "thead" => {
                if let Some(t) = table_draft.as_mut()
                    && t.depth == 1
                {
                    t.in_thead = true;
                }
            }
            "tbody" | "tfoot" => {
                if let Some(t) = table_draft.as_mut()
                    && t.depth == 1
                {
                    t.finish_row(&mut truncated);
                    t.in_thead = false;
                }
            }
            "tr" => {
                if let Some(t) = table_draft.as_mut() {
                    if t.depth == 1 {
                        t.finish_row(&mut truncated);
                        t.in_row = true;
                        t.current_row_all_th = true;
                    } else {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                } else if list_draft.is_some() {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "th" | "td" => {
                if let Some(t) = table_draft.as_mut() {
                    if t.depth == 1 {
                        if !t.in_row {
                            t.in_row = true;
                            t.current_row_all_th = true;
                        }
                        t.finish_cell(&mut truncated);
                        t.in_cell = true;
                        t.current_cell_is_th = tag_name == "th";
                    } else {
                        mark_nested_break(&mut table_draft, &mut list_draft);
                    }
                } else if list_draft.is_some() {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "ul" | "ol" => {
                if let Some(l) = list_draft.as_mut() {
                    l.finish_item(&mut truncated);
                    l.depth += 1;
                } else if table_draft.is_none() {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                    list_draft = Some(HtmlListDraft::new(tag_name == "ol"));
                } else {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            "li" => {
                if let Some(l) = list_draft.as_mut() {
                    l.finish_item(&mut truncated);
                    l.in_item = true;
                } else if table_draft.is_some() {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            tag if is_block_container(tag) => {
                if table_draft.is_none()
                    && list_draft.is_none()
                    && (active_block.is_some() || !text_buf.trim().is_empty())
                {
                    flush_text_block(
                        &mut nodes,
                        &mut active_block,
                        &mut text_buf,
                        &mut text_pending_space,
                        &mut truncated,
                    );
                } else if table_draft.is_some() || list_draft.is_some() {
                    mark_nested_break(&mut table_draft, &mut list_draft);
                }
            }
            _ => {}
        }
    }

    if let Some(t) = table_draft.take()
        && let Some(node) = t.into_node(&mut truncated)
    {
        push_node(&mut nodes, node, &mut truncated);
    }
    if let Some(l) = list_draft.take()
        && let Some(node) = l.into_node(&mut truncated)
    {
        push_node(&mut nodes, node, &mut truncated);
    }
    flush_text_block(
        &mut nodes,
        &mut active_block,
        &mut text_buf,
        &mut text_pending_space,
        &mut truncated,
    );

    if nodes.is_empty() {
        return HtmlResultPreview::unsupported("no_renderable_content", stripped_count, truncated);
    }
    HtmlResultPreview {
        schema: HTML_PREVIEW_SCHEMA,
        supported: true,
        nodes,
        stripped_count,
        truncated,
        unsupported_reason: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_result_preview_projects_table_and_strips_active_content() {
        let html = concat!(
            "<section>",
            "<h2>대화 검색 속도</h2>",
            "<table>",
            "<tr><th>측정값</th><th>개선 전</th><th>개선 후</th></tr>",
            "<tr><th>중앙값</th><td>420 ms</td><td>86 ms</td></tr>",
            "<tr><th>가장 느린 5%</th><td>810 ms</td><td>154 ms</td></tr>",
            "</table>",
            "<p>대화 1만 건 · 같은 검색어로 20회 측정</p>",
            "<script>alert(1)</script>",
            "<img src=\"https://evil.example/tracker.png\" onerror=\"alert(2)\">",
            "<a href=\"javascript:alert(3)\">안전 텍스트</a>",
            "<form><button>Approve</button></form>",
            "<iframe src=\"https://evil.example/frame\"></iframe>",
            "<svg><svg/>dropped</svg>",
            "<ul><li>첫째</li><li>둘째</li></ul>",
            "<pre>line1\n  line2</pre>",
            "<blockquote>인용</blockquote>",
            "<hr>",
            "</section>",
        );
        let preview = build_html_result_preview(html);
        assert_eq!(preview.schema, HTML_PREVIEW_SCHEMA);
        assert!(preview.supported);
        assert!(!preview.truncated);
        assert!(preview.stripped_count >= 6);
        assert!(preview.unsupported_reason.is_none());
        let json = serde_json::to_string(&preview).expect("serialize preview");
        assert!(!json.contains("evil.example"));
        assert!(!json.contains("alert("));
        assert!(!json.contains("Approve"));
        assert!(!json.contains("dropped"));
        assert!(!json.contains("javascript:"));
        assert_eq!(
            preview.nodes[0],
            HtmlPreviewNode::Heading {
                level: 2,
                text: "대화 검색 속도".to_string(),
            }
        );
        assert_eq!(
            preview.nodes[1],
            HtmlPreviewNode::Table {
                caption: None,
                headers: vec![
                    "측정값".to_string(),
                    "개선 전".to_string(),
                    "개선 후".to_string(),
                ],
                rows: vec![
                    vec![
                        "중앙값".to_string(),
                        "420 ms".to_string(),
                        "86 ms".to_string(),
                    ],
                    vec![
                        "가장 느린 5%".to_string(),
                        "810 ms".to_string(),
                        "154 ms".to_string(),
                    ],
                ],
            }
        );
        assert!(preview.nodes.contains(&HtmlPreviewNode::Paragraph {
            text: "대화 1만 건 · 같은 검색어로 20회 측정".to_string(),
        }));
        assert!(preview.nodes.contains(&HtmlPreviewNode::Paragraph {
            text: "안전 텍스트".to_string(),
        }));
        assert!(preview.nodes.contains(&HtmlPreviewNode::List {
            ordered: false,
            items: vec!["첫째".to_string(), "둘째".to_string()],
        }));
        assert!(preview.nodes.contains(&HtmlPreviewNode::Code {
            text: "line1\n  line2".to_string(),
        }));
        assert!(preview.nodes.contains(&HtmlPreviewNode::Quote {
            text: "인용".to_string(),
        }));
        assert!(preview.nodes.contains(&HtmlPreviewNode::Divider));
    }

    #[test]
    fn html_result_preview_fails_closed_for_script_only_unclosed_and_oversized() {
        let only_script = build_html_result_preview("<script>alert(1)</script>");
        assert!(!only_script.supported);
        assert!(only_script.nodes.is_empty());
        assert_eq!(
            only_script.unsupported_reason.as_deref(),
            Some("no_renderable_content")
        );
        assert!(only_script.stripped_count >= 1);

        let unclosed = build_html_result_preview("<p>앞</p><script>alert(1)<p>뒤</p>");
        assert!(unclosed.supported);
        assert_eq!(
            unclosed.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "앞".to_string(),
            }]
        );

        let oversized = "x".repeat(MAX_HTML_PREVIEW_BYTES + 1);
        let too_large = build_html_result_preview(&oversized);
        assert!(!too_large.supported);
        assert!(too_large.truncated);
        assert_eq!(
            too_large.unsupported_reason.as_deref(),
            Some("html_too_large")
        );
    }

    #[test]
    fn html_result_preview_preserves_body_after_rawtext_inline_spaces_and_angle_brackets() {
        for case in [
            "<script>// don't</script><p>안전 본문</p>",
            "<script>const x = \"<script>\";</script><p>안전 본문</p>",
            "<script>for(i=0;i<n;i++){}</script><p>안전 본문</p>",
            "<STYLE>body{content:\"'\"}\n</STYLE><p>안전 본문</p>",
        ] {
            let preview = build_html_result_preview(case);
            assert!(preview.supported, "failed for {case}");
            assert_eq!(
                preview.nodes,
                vec![HtmlPreviewNode::Paragraph {
                    text: "안전 본문".to_string(),
                }],
                "unexpected nodes for {case}"
            );
        }

        let spaced = build_html_result_preview("<p>총 <strong>3건</strong> 완료</p>");
        assert_eq!(
            spaced.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "총 3건 완료".to_string(),
            }]
        );

        let cmp = build_html_result_preview("<p>응답 5 < 10 ms</p>");
        assert_eq!(cmp.stripped_count, 0);
        assert_eq!(
            cmp.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "응답 5 < 10 ms".to_string(),
            }]
        );

        let divs = build_html_result_preview("<div>A</div><div>B</div><dt>T</dt><dd>D</dd>");
        assert_eq!(
            divs.nodes,
            vec![
                HtmlPreviewNode::Paragraph {
                    text: "A".to_string()
                },
                HtmlPreviewNode::Paragraph {
                    text: "B".to_string()
                },
                HtmlPreviewNode::Paragraph {
                    text: "T".to_string()
                },
                HtmlPreviewNode::Paragraph {
                    text: "D".to_string()
                },
            ]
        );

        let nested = build_html_result_preview("<ul><li>A<ul><li>B</li></ul></li><li>C</li></ul>");
        assert_eq!(
            nested.nodes,
            vec![HtmlPreviewNode::List {
                ordered: false,
                items: vec!["A".to_string(), "B".to_string(), "C".to_string()],
            }]
        );
    }

    #[test]
    fn html_result_preview_sets_truncated_when_limits_exceeded() {
        let mut html = String::from("<table>");
        for idx in 0..=MAX_HTML_PREVIEW_TABLE_ROWS {
            html.push_str(&format!("<tr><td>row-{idx}</td></tr>"));
        }
        html.push_str("</table>");
        let preview = build_html_result_preview(&html);
        assert!(preview.supported);
        assert!(preview.truncated);
    }

    #[test]
    fn html_result_preview_handles_rawtext_in_drop_stack_cell_blocks_and_nested_tables() {
        let svg_script =
            build_html_result_preview("<svg><script>const s=\"<svg>\";</script></svg><p>본문</p>");
        assert!(svg_script.supported);
        assert_eq!(
            svg_script.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "본문".to_string(),
            }]
        );

        let svg_self_closing_style =
            build_html_result_preview("<svg><style/><path/></svg><p>본문</p>");
        assert!(svg_self_closing_style.supported);
        assert_eq!(
            svg_self_closing_style.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "본문".to_string(),
            }]
        );

        let svg_self_closing_title =
            build_html_result_preview("<svg><title/><script href=\"x\"/></svg><p>본문</p>");
        assert!(svg_self_closing_title.supported);
        assert_eq!(
            svg_self_closing_title.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "본문".to_string(),
            }]
        );

        let html_self_closing_script = build_html_result_preview("<script src=\"x\"/><p>차단</p>");
        assert!(!html_self_closing_script.supported);
        assert!(html_self_closing_script.nodes.is_empty());

        let html_self_closing_style = build_html_result_preview("<style/><p>차단</p>");
        assert!(!html_self_closing_style.supported);
        assert!(html_self_closing_style.nodes.is_empty());

        let math_self_closing =
            build_html_result_preview("<math><style/><mi>x</mi></math><p>수식뒤</p>");
        assert!(math_self_closing.supported);
        assert_eq!(
            math_self_closing.nodes,
            vec![HtmlPreviewNode::Paragraph {
                text: "수식뒤".to_string(),
            }]
        );

        let cell_blocks = build_html_result_preview(
            "<table><tr><td><div>420</div><div>86</div></td></tr></table>",
        );
        assert_eq!(
            cell_blocks.nodes,
            vec![HtmlPreviewNode::Table {
                caption: None,
                headers: vec![],
                rows: vec![vec!["420 86".to_string()]],
            }]
        );

        let cell_list = build_html_result_preview(
            "<table><tr><td><ul><li>420</li><li>86</li></ul></td></tr></table>",
        );
        assert_eq!(
            cell_list.nodes,
            vec![HtmlPreviewNode::Table {
                caption: None,
                headers: vec![],
                rows: vec![vec!["420 86".to_string()]],
            }]
        );

        let list_table = build_html_result_preview(
            "<ul><li><table><tr><td>420</td><td>86</td></tr></table></li></ul>",
        );
        assert_eq!(
            list_table.nodes,
            vec![HtmlPreviewNode::List {
                ordered: false,
                items: vec!["420 86".to_string()],
            }]
        );

        let list_blocks = build_html_result_preview("<ul><li><p>첫째</p><p>설명</p></li></ul>");
        assert_eq!(
            list_blocks.nodes,
            vec![HtmlPreviewNode::List {
                ordered: false,
                items: vec!["첫째 설명".to_string()],
            }]
        );

        let nested_table = build_html_result_preview(
            "<table><tr><td>외부<table><tr><td>내부</td></tr></table></td></tr><tr><td>다음</td></tr></table>",
        );
        assert_eq!(
            nested_table.nodes,
            vec![HtmlPreviewNode::Table {
                caption: None,
                headers: vec![],
                rows: vec![vec!["외부 내부".to_string()], vec!["다음".to_string()],],
            }]
        );
    }
}
