use std::ops::Range;

use super::lexer::{Kind, Token, parse_number, tokenize};
use super::table::{TokenEntry, TokenTable};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Usage {
    Padding,
    Margin,
    Gap,
    Offset,
    Size,
    Radius,
    Text,
    LineHeight,
    Border,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Spacing,
    Size,
    Text,
    Radius,
    LineHeight,
    Border,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    Scale,
    Legacy,
    Ambiguous,
    OffScale,
    Dim,
    Unclassified,
}

const PADDING: [&str; 7] = ["p", "pt", "pb", "pl", "pr", "px", "py"];
const MARGIN: [&str; 7] = ["m", "mt", "mb", "ml", "mr", "mx", "my"];
const GAP: [&str; 3] = ["gap", "gap_x", "gap_y"];
const OFFSET: [&str; 5] = ["top", "bottom", "left", "right", "inset"];
const SIZE: [&str; 8] = [
    "w",
    "h",
    "size",
    "min_w",
    "min_h",
    "max_w",
    "max_h",
    "flex_basis",
];
const RADIUS: [&str; 9] = [
    "rounded",
    "rounded_t",
    "rounded_b",
    "rounded_l",
    "rounded_r",
    "rounded_tl",
    "rounded_tr",
    "rounded_bl",
    "rounded_br",
];
const BORDER: [&str; 7] = [
    "border", "border_t", "border_b", "border_l", "border_r", "border_x", "border_y",
];

const REM_PX: f32 = 16.0;
const BOX_SUFFIX_REMS: [(&str, f32); 29] = [
    ("0p5", 0.125),
    ("1", 0.25),
    ("1p5", 0.375),
    ("2", 0.5),
    ("2p5", 0.625),
    ("3", 0.75),
    ("3p5", 0.875),
    ("4", 1.0),
    ("5", 1.25),
    ("6", 1.5),
    ("7", 1.75),
    ("8", 2.0),
    ("9", 2.25),
    ("10", 2.5),
    ("11", 2.75),
    ("12", 3.0),
    ("16", 4.0),
    ("20", 5.0),
    ("24", 6.0),
    ("32", 8.0),
    ("40", 10.0),
    ("48", 12.0),
    ("56", 14.0),
    ("64", 16.0),
    ("72", 18.0),
    ("80", 20.0),
    ("96", 24.0),
    ("112", 28.0),
    ("128", 32.0),
];
const BOX_SUFFIX_PX: &str = "px";
const CORNER_SUFFIX_REMS: [(&str, f32); 7] = [
    ("xs", 0.125),
    ("sm", 0.25),
    ("md", 0.375),
    ("lg", 0.5),
    ("xl", 0.75),
    ("2xl", 1.0),
    ("3xl", 1.5),
];
const TEXT_HELPER_REMS: [(&str, f32); 7] = [
    ("text_xs", 0.75),
    ("text_sm", 0.875),
    ("text_base", 1.0),
    ("text_lg", 1.125),
    ("text_xl", 1.25),
    ("text_2xl", 1.5),
    ("text_3xl", 1.875),
];

impl Usage {
    pub fn from_method(name: &str) -> Usage {
        let table: [(&[&str], Usage); 7] = [
            (&PADDING, Usage::Padding),
            (&MARGIN, Usage::Margin),
            (&GAP, Usage::Gap),
            (&OFFSET, Usage::Offset),
            (&SIZE, Usage::Size),
            (&RADIUS, Usage::Radius),
            (&BORDER, Usage::Border),
        ];
        if let Some((_, usage)) = table.iter().find(|(names, _)| names.contains(&name)) {
            return *usage;
        }
        match name {
            "text_size" => Usage::Text,
            "line_height" => Usage::LineHeight,
            _ => Usage::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Usage::Padding => "padding",
            Usage::Margin => "margin",
            Usage::Gap => "gap",
            Usage::Offset => "offset",
            Usage::Size => "size",
            Usage::Radius => "radius",
            Usage::Text => "text",
            Usage::LineHeight => "line-height",
            Usage::Border => "border",
            Usage::Other => "other",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Usage::Padding | Usage::Margin | Usage::Gap | Usage::Offset => Group::Spacing,
            Usage::Size => Group::Size,
            Usage::Radius => Group::Radius,
            Usage::Text => Group::Text,
            Usage::LineHeight => Group::LineHeight,
            Usage::Border => Group::Border,
            Usage::Other => Group::Other,
        }
    }
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Spacing => "spacing",
            Group::Size => "size",
            Group::Text => "text",
            Group::Radius => "radius",
            Group::LineHeight => "line-height",
            Group::Border => "border",
            Group::Other => "other",
        }
    }
}

impl Class {
    pub const ALL: [Class; 6] = [
        Class::Scale,
        Class::Legacy,
        Class::Ambiguous,
        Class::OffScale,
        Class::Dim,
        Class::Unclassified,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Class::Scale => "scale",
            Class::Legacy => "legacy",
            Class::Ambiguous => "ambiguous",
            Class::OffScale => "off-scale",
            Class::Dim => "dim",
            Class::Unclassified => "unclassified",
        }
    }

    pub fn substitutable(self) -> bool {
        matches!(self, Class::Scale | Class::Legacy)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolution {
    pub class: Class,
    pub token: Option<String>,
}

pub fn resolve(table: &TokenTable, group: Group, value: f32) -> Resolution {
    let is_line_height = |e: &&TokenEntry| e.name.starts_with("LH_");
    let (canonical, legacy, miss): (Vec<&TokenEntry>, Vec<&TokenEntry>, Class) = match group {
        Group::Spacing => (
            table.in_module("space").collect(),
            table.in_module("space::legacy").collect(),
            Class::OffScale,
        ),
        Group::Radius => (
            table.in_module("radius").collect(),
            Vec::new(),
            Class::OffScale,
        ),
        Group::Text => (
            table
                .in_module("type_scale")
                .filter(|e| !is_line_height(e))
                .collect(),
            table.in_module("type_scale::legacy").collect(),
            Class::OffScale,
        ),
        Group::LineHeight => (
            table
                .in_module("type_scale")
                .filter(is_line_height)
                .collect(),
            Vec::new(),
            Class::OffScale,
        ),
        Group::Size => (table.in_module("border").collect(), Vec::new(), Class::Dim),
        Group::Border => (
            table.in_module("border").collect(),
            Vec::new(),
            Class::OffScale,
        ),
        Group::Other => {
            return Resolution {
                class: Class::Unclassified,
                token: None,
            };
        }
    };
    for (entries, class) in [(canonical, Class::Scale), (legacy, Class::Legacy)] {
        let hits: Vec<&TokenEntry> = entries
            .into_iter()
            .filter(|e| e.value.to_bits() == value.to_bits())
            .collect();
        match hits.as_slice() {
            [] => continue,
            [one] => {
                return Resolution {
                    class,
                    token: Some(one.path()),
                };
            }
            _ => {
                return Resolution {
                    class: Class::Ambiguous,
                    token: None,
                };
            }
        }
    }
    Resolution {
        class: miss,
        token: None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PxSite {
    pub line: usize,
    pub method: Option<String>,
    pub usage: Usage,
    pub value: f32,
    pub literal: Range<usize>,
    pub negative: bool,
    pub resolution: Resolution,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HelperSite {
    pub line: usize,
    pub name: String,
    pub usage: Usage,
    pub value: f32,
    pub resolution: Resolution,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileScan {
    pub px_literals: Vec<PxSite>,
    pub px_expressions: usize,
    pub helpers: Vec<HelperSite>,
}

pub fn scan_source(src: &str, table: &TokenTable) -> FileScan {
    let tokens = tokenize(src);
    let skipped = test_module_ranges(src, &tokens);
    let in_test = |offset: usize| skipped.iter().any(|r| r.contains(&offset));
    let mut scan = FileScan::default();
    for i in 0..tokens.len() {
        if in_test(tokens[i].start) {
            continue;
        }
        if is_px_call(src, &tokens, i) {
            match px_literal_arg(src, &tokens, i) {
                Some(site) if site.value != 0.0 => {
                    let mut site = site;
                    site.resolution = resolve(table, site.usage.group(), site.value);
                    scan.px_literals.push(site);
                }
                Some(_) => {}
                None if px_arg_has_number(src, &tokens, i) => scan.px_expressions += 1,
                None => {}
            }
            continue;
        }
        if let Some(mut helper) = numeric_helper(src, &tokens, i) {
            helper.resolution = resolve(table, helper.usage.group(), helper.value);
            scan.helpers.push(helper);
        }
    }
    scan
}

fn is_px_call(src: &str, tokens: &[Token], i: usize) -> bool {
    let token = tokens[i];
    if !token.is_ident(src, "px") || !tokens.get(i + 1).is_some_and(|t| t.is_punct(src, "(")) {
        return false;
    }
    let prev = i.checked_sub(1).map(|p| tokens[p]);
    !prev.is_some_and(|p| p.is_punct(src, ".") || p.is_ident(src, "fn"))
}

fn closing_paren(src: &str, tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, token) in tokens[open..].iter().enumerate() {
        if token.is_punct(src, "(") {
            depth += 1;
        } else if token.is_punct(src, ")") {
            depth -= 1;
            if depth == 0 {
                return Some(open + offset);
            }
        }
    }
    None
}

fn px_literal_arg(src: &str, tokens: &[Token], i: usize) -> Option<PxSite> {
    let close = closing_paren(src, tokens, i + 1)?;
    let inner = &tokens[i + 2..close];
    let (negative, number) = match inner {
        [n] => (false, *n),
        [n, comma] if comma.is_punct(src, ",") => (false, *n),
        [minus, n] if minus.is_punct(src, "-") => (true, *n),
        [minus, n, comma] if minus.is_punct(src, "-") && comma.is_punct(src, ",") => (true, *n),
        _ => return None,
    };
    if number.kind != Kind::Number {
        return None;
    }
    let magnitude = parse_number(number.text(src))?;
    let value = if negative { -magnitude } else { magnitude };
    let method = method_receiving(src, tokens, i, close);
    let usage = method.as_deref().map_or(Usage::Other, Usage::from_method);
    let start = if negative {
        inner[0].start
    } else {
        number.start
    };
    Some(PxSite {
        line: number.line,
        method,
        usage,
        value,
        literal: start..number.end,
        negative,
        resolution: Resolution {
            class: Class::Unclassified,
            token: None,
        },
    })
}

fn method_receiving(src: &str, tokens: &[Token], px_at: usize, px_close: usize) -> Option<String> {
    let open = px_at.checked_sub(1)?;
    let name = open.checked_sub(1)?;
    let dot = name.checked_sub(1)?;
    let is_method = tokens[open].is_punct(src, "(")
        && tokens[name].kind == Kind::Ident
        && tokens[dot].is_punct(src, ".");
    if !is_method {
        return None;
    }
    let mut after = px_close + 1;
    if tokens.get(after).is_some_and(|t| t.is_punct(src, ",")) {
        after += 1;
    }
    tokens
        .get(after)
        .is_some_and(|t| t.is_punct(src, ")"))
        .then(|| tokens[name].text(src).to_string())
}

fn px_arg_has_number(src: &str, tokens: &[Token], i: usize) -> bool {
    let Some(close) = closing_paren(src, tokens, i + 1) else {
        return false;
    };
    tokens[i + 2..close]
        .iter()
        .any(|t| t.kind == Kind::Number && parse_number(t.text(src)).is_some_and(|v| v != 0.0))
}

fn numeric_helper(src: &str, tokens: &[Token], i: usize) -> Option<HelperSite> {
    let token = tokens[i];
    if token.kind != Kind::Ident {
        return None;
    }
    let is_unit_call = i > 0
        && tokens[i - 1].is_punct(src, ".")
        && tokens.get(i + 1).is_some_and(|t| t.is_punct(src, "("))
        && tokens.get(i + 2).is_some_and(|t| t.is_punct(src, ")"));
    if !is_unit_call {
        return None;
    }
    let name = token.text(src);
    let (usage, value) = helper_value(name)?;
    Some(HelperSite {
        line: token.line,
        name: name.to_string(),
        usage,
        value,
        resolution: Resolution {
            class: Class::Unclassified,
            token: None,
        },
    })
}

pub fn helper_value(name: &str) -> Option<(Usage, f32)> {
    if let Some((_, rems)) = TEXT_HELPER_REMS.iter().find(|(n, _)| *n == name) {
        return Some((Usage::Text, rems * REM_PX));
    }
    let suffix_after = |prefix: &str| name.strip_prefix(prefix)?.strip_prefix('_');
    for prefix in RADIUS {
        if let Some((_, rems)) = suffix_after(prefix)
            .and_then(|s| CORNER_SUFFIX_REMS.iter().find(|(suffix, _)| *suffix == s))
        {
            return Some((Usage::Radius, rems * REM_PX));
        }
    }
    for prefix in BORDER {
        if let Some(width) = suffix_after(prefix)
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|w| *w >= 2)
        {
            return Some((Usage::Border, f32::from(width)));
        }
    }
    let box_prefixes = PADDING
        .iter()
        .chain(MARGIN.iter())
        .chain(GAP.iter())
        .chain(OFFSET.iter())
        .chain(SIZE.iter().filter(|p| **p != "flex_basis"));
    for prefix in box_prefixes {
        let Some(suffix) = suffix_after(prefix) else {
            continue;
        };
        let (sign, length) = match suffix.strip_prefix("neg_") {
            Some(rest) => (-1.0, rest),
            None => (1.0, suffix),
        };
        let px = if length == BOX_SUFFIX_PX {
            Some(1.0)
        } else {
            BOX_SUFFIX_REMS
                .iter()
                .find(|(s, _)| *s == length)
                .map(|(_, rems)| rems * REM_PX)
        };
        if let Some(px) = px {
            return Some((Usage::from_method(prefix), sign * px));
        }
    }
    None
}

pub fn test_module_ranges(src: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if !is_cfg_test_attr(src, tokens, i) {
            i += 1;
            continue;
        }
        let mut j = i + 7;
        while tokens.get(j).is_some_and(|t| t.is_punct(src, "#")) {
            j = skip_attribute(src, tokens, j);
        }
        if tokens.get(j).is_some_and(|t| t.is_ident(src, "pub")) {
            j += 1;
            if tokens.get(j).is_some_and(|t| t.is_punct(src, "(")) {
                j = closing_paren(src, tokens, j).map_or(tokens.len(), |c| c + 1);
            }
        }
        let is_inline_mod = tokens.get(j).is_some_and(|t| t.is_ident(src, "mod"))
            && tokens.get(j + 1).is_some_and(|t| t.kind == Kind::Ident)
            && tokens.get(j + 2).is_some_and(|t| t.is_punct(src, "{"));
        if is_inline_mod {
            let open = j + 2;
            let close = matching_brace(src, tokens, open).unwrap_or(tokens.len() - 1);
            ranges.push(tokens[open].start..tokens[close].end);
            i = close + 1;
            continue;
        }
        i = j.max(i + 1);
    }
    ranges
}

fn is_cfg_test_attr(src: &str, tokens: &[Token], i: usize) -> bool {
    let Some(window) = tokens.get(i..i + 7) else {
        return false;
    };
    let expected = ["#", "[", "cfg", "(", "test", ")", "]"];
    window
        .iter()
        .zip(expected)
        .all(|(t, text)| t.text(src) == text)
}

fn skip_attribute(src: &str, tokens: &[Token], hash: usize) -> usize {
    let open = hash + 1;
    if !tokens.get(open).is_some_and(|t| t.is_punct(src, "[")) {
        return hash + 1;
    }
    let mut depth = 0usize;
    for (offset, token) in tokens[open..].iter().enumerate() {
        if token.is_punct(src, "[") {
            depth += 1;
        } else if token.is_punct(src, "]") {
            depth -= 1;
            if depth == 0 {
                return open + offset + 1;
            }
        }
    }
    tokens.len()
}

pub fn matching_brace(src: &str, tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, token) in tokens[open..].iter().enumerate() {
        if token.is_punct(src, "{") {
            depth += 1;
        } else if token.is_punct(src, "}") {
            depth -= 1;
            if depth == 0 {
                return Some(open + offset);
            }
        }
    }
    None
}
