use std::ops::Range;

use super::lexer::{Kind, Token, is_test_attribute, outer_attribute_end, parse_number, tokenize};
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

const GPUI_CRATE: &str = "gpui";
const ITEM_KEYWORDS: [&str; 16] = [
    "fn",
    "let",
    "impl",
    "struct",
    "enum",
    "union",
    "trait",
    "mod",
    "const",
    "static",
    "type",
    "use",
    "unsafe",
    "async",
    "extern",
    "macro_rules",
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
            table.in_module("radius::legacy").collect(),
            Class::OffScale,
        ),
        Group::Text => (
            table
                .in_module("type_scale")
                .filter(|e| !is_line_height(e))
                .collect(),
            table
                .in_module("type_scale::legacy")
                .filter(|e| !is_line_height(e))
                .collect(),
            Class::OffScale,
        ),
        Group::LineHeight => (
            table
                .in_module("type_scale")
                .filter(is_line_height)
                .collect(),
            table
                .in_module("type_scale::legacy")
                .filter(is_line_height)
                .collect(),
            Class::OffScale,
        ),
        Group::Size => (
            table
                .in_module("border")
                .filter(|e| e.name == "HAIRLINE")
                .collect(),
            Vec::new(),
            Class::Dim,
        ),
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
    pub method: &'static str,
    pub range: Range<usize>,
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
    let skipped = test_item_ranges(src, &tokens);
    let in_test = |offset: usize| skipped.iter().any(|r| r.contains(&offset));
    let mut scan = FileScan::default();
    for i in 0..tokens.len() {
        if in_test(tokens[i].start) {
            continue;
        }
        if let Some(call_start) = px_call_start(src, &tokens, i) {
            match px_literal_arg(src, &tokens, call_start, i) {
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

fn px_call_start(src: &str, tokens: &[Token], i: usize) -> Option<usize> {
    let token = tokens[i];
    if !token.is_ident(src, "px") || !tokens.get(i + 1).is_some_and(|t| t.is_punct(src, "(")) {
        return None;
    }
    let punct_at = |k: usize, text: &str| tokens.get(k).is_some_and(|t| t.is_punct(src, text));
    if i >= 2 && punct_at(i - 1, ":") && punct_at(i - 2, ":") {
        let is_gpui_path =
            i >= 3 && tokens[i - 3].is_ident(src, GPUI_CRATE) && !(i >= 4 && punct_at(i - 4, ":"));
        return is_gpui_path.then(|| i - 3);
    }
    let prev = i.checked_sub(1).map(|p| tokens[p]);
    (!prev.is_some_and(|p| p.is_punct(src, ".") || p.is_ident(src, "fn"))).then_some(i)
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

fn px_literal_arg(src: &str, tokens: &[Token], call_start: usize, i: usize) -> Option<PxSite> {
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
    let method = method_receiving(src, tokens, call_start, close);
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
        && tokens[dot].is_punct(src, ".")
        && !(dot > 0 && tokens[dot - 1].is_punct(src, "."));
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
        && !(i >= 2 && tokens[i - 2].is_punct(src, "."))
        && tokens.get(i + 1).is_some_and(|t| t.is_punct(src, "("))
        && tokens.get(i + 2).is_some_and(|t| t.is_punct(src, ")"));
    if !is_unit_call {
        return None;
    }
    let name = token.text(src);
    let (method, usage, value) = parse_helper(name)?;
    Some(HelperSite {
        line: token.line,
        name: name.to_string(),
        method,
        range: token.start..tokens[i + 2].end,
        usage,
        value,
        resolution: Resolution {
            class: Class::Unclassified,
            token: None,
        },
    })
}

pub fn helper_value(name: &str) -> Option<(Usage, f32)> {
    parse_helper(name).map(|(_, usage, value)| (usage, value))
}

pub fn parse_helper(name: &str) -> Option<(&'static str, Usage, f32)> {
    if let Some((_, rems)) = TEXT_HELPER_REMS.iter().find(|(n, _)| *n == name) {
        return Some(("text_size", Usage::Text, rems * REM_PX));
    }
    let suffix_after = |prefix: &str| name.strip_prefix(prefix)?.strip_prefix('_');
    for prefix in RADIUS {
        if let Some((_, rems)) = suffix_after(prefix)
            .and_then(|s| CORNER_SUFFIX_REMS.iter().find(|(suffix, _)| *suffix == s))
        {
            return Some((prefix, Usage::Radius, rems * REM_PX));
        }
    }
    for prefix in BORDER {
        if let Some(width) = suffix_after(prefix)
            .filter(|s| {
                !s.is_empty() && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
            })
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|w| *w >= 2)
        {
            return Some((prefix, Usage::Border, f32::from(width)));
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
            return Some((prefix, Usage::from_method(prefix), sign * px));
        }
    }
    None
}

pub fn test_item_ranges(src: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let Some(attr_end) = outer_attribute_end(src, tokens, i) else {
            i += 1;
            continue;
        };
        if !is_test_attribute(src, &tokens[i + 2..attr_end - 1]) {
            i = attr_end;
            continue;
        }
        let mut item = attr_end;
        while let Some(next) = outer_attribute_end(src, tokens, item) {
            item = next;
        }
        let last = item_end(src, tokens, item).unwrap_or(tokens.len() - 1);
        ranges.push(tokens[i].start..tokens[last].end);
        i = last + 1;
    }
    ranges
}

fn item_end(src: &str, tokens: &[Token], start: usize) -> Option<usize> {
    let in_list = !starts_item(src, tokens, start);
    let mut nesting = 0usize;
    for (offset, token) in tokens.get(start..)?.iter().enumerate() {
        let at = start + offset;
        if token.kind != Kind::Punct {
            continue;
        }
        match token.text(src) {
            "(" | "[" => nesting += 1,
            ")" | "]" | "}" if nesting == 0 => return Some(at.saturating_sub(1).max(start)),
            ")" | "]" => nesting -= 1,
            ";" if nesting == 0 => return Some(at),
            "," if nesting == 0 && in_list => return Some(at),
            "{" if nesting == 0 => {
                let close = matching_brace(src, tokens, at)?;
                let trailing_comma =
                    in_list && tokens.get(close + 1).is_some_and(|t| t.is_punct(src, ","));
                return Some(if trailing_comma { close + 1 } else { close });
            }
            _ => {}
        }
    }
    None
}

fn starts_item(src: &str, tokens: &[Token], start: usize) -> bool {
    let mut k = start;
    if tokens.get(k).is_some_and(|t| t.is_ident(src, "pub")) {
        k += 1;
        if tokens.get(k).is_some_and(|t| t.is_punct(src, "(")) {
            let Some(close) = closing_paren(src, tokens, k) else {
                return false;
            };
            k = close + 1;
        }
    }
    tokens
        .get(k)
        .is_some_and(|t| t.kind == Kind::Ident && ITEM_KEYWORDS.contains(&t.text(src)))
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

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: &str = "pub mod space {\n    pub const S2U: f32 = 8.0;\n}\n";

    fn table() -> TokenTable {
        TokenTable::parse(THEME).expect("theme")
    }

    #[test]
    fn gpui_path_calls_keep_their_receiving_method() {
        let src =
            "fn f() {\n    div().gap(gpui::px(8.0)).gap(other::px(8.0)).gap(::gpui::px(8.0));\n}\n";
        let scan = scan_source(src, &table());
        let sites: Vec<(Usage, Option<&str>)> = scan
            .px_literals
            .iter()
            .map(|s| (s.usage, s.resolution.token.as_deref()))
            .collect();
        assert_eq!(sites, vec![(Usage::Gap, Some("space::S2U"))]);
    }

    #[test]
    fn test_only_fields_and_arms_end_at_their_own_comma() {
        let src = "struct Options {\n    #[cfg(test)]\n    probe: bool,\n    width: f32,\n}\nimpl Options {\n    fn live() {\n        div().gap(px(8.0));\n    }\n}\nfn build() -> Options {\n    Options {\n        #[cfg(test)]\n        probe: true,\n        width: 1.0,\n    }\n}\nfn after_literal() {\n    div().gap(px(8.0));\n}\nfn pick(kind: Kind) {\n    match kind {\n        #[cfg(test)]\n        Kind::Probe => div().gap(px(8.0)),\n        Kind::Live => div().gap(px(8.0)),\n    };\n}\nfn tail() {\n    let o = Options {\n        width: 1.0,\n        #[cfg(test)]\n        probe: true\n    };\n    div().gap(px(8.0));\n}\n";
        let scan = scan_source(src, &table());
        let lines: Vec<usize> = scan.px_literals.iter().map(|s| s.line).collect();
        assert_eq!(lines, vec![8, 19, 25, 34]);
    }

    #[test]
    fn test_only_tail_field_ends_before_the_unmatched_closer() {
        let src = "fn build() -> Options {\n    Options {\n        width: 1.0,\n        #[cfg(test)]\n        probe: true\n    }\n}\nfn live() {\n    div().gap(px(8.0));\n}\n";
        let scan = scan_source(src, &table());
        let lines: Vec<usize> = scan.px_literals.iter().map(|s| s.line).collect();
        assert_eq!(lines, vec![9]);
    }

    #[test]
    fn test_only_let_statements_end_at_their_semicolon() {
        let src = "fn live() {\n    #[cfg(test)]\n    let m: HashMap<u8, Pixels> = HashMap::from([(1, px(8.0))]);\n    div().gap(px(8.0));\n    #[cfg(test)]\n    let g = |a, b| px(8.0);\n    div().gap(px(8.0));\n}\n";
        let scan = scan_source(src, &table());
        let lines: Vec<usize> = scan.px_literals.iter().map(|s| s.line).collect();
        assert_eq!(lines, vec![4, 7]);
    }

    #[test]
    fn test_only_items_are_not_scanned() {
        let src = "fn live() {\n    div().gap(px(8.0));\n}\n#[cfg(test)]\nfn helper() {\n    div().gap(px(8.0));\n}\n#[cfg(all(test, feature = \"x\"))]\nimpl Probe {\n    fn f() {\n        div().p_2().gap(px(8.0));\n    }\n}\n#[cfg(test)]\nconst EDGE: Pixels = px(8.0);\n#[test]\nfn case() {\n    div().gap(px(8.0));\n}\n#[cfg(not(test))]\nfn shipped() {\n    div().gap(px(8.0));\n}\n";
        let scan = scan_source(src, &table());
        let lines: Vec<usize> = scan.px_literals.iter().map(|s| s.line).collect();
        assert_eq!(lines, vec![2, 22]);
        assert!(scan.helpers.is_empty());
    }

    #[test]
    fn resolves_radius_legacy_line_height_legacy_and_keeps_2px_size_as_dim() {
        let theme_src = "pub mod border {\n    pub const HAIRLINE: f32 = 1.0;\n    pub const THICK: f32 = 2.0;\n}\npub mod radius {\n    pub const XS: f32 = 5.0;\n    pub mod legacy {\n        pub const R4: f32 = 4.0;\n        pub const R6: f32 = 6.0;\n        pub const R8: f32 = 8.0;\n    }\n}\npub mod type_scale {\n    pub const BODY: f32 = 14.0;\n    pub const LH_BODY: f32 = 22.0;\n    pub mod legacy {\n        pub const T12: f32 = 12.0;\n        pub const LH_19: f32 = 19.0;\n    }\n}\n";
        let tbl = TokenTable::parse(theme_src).expect("theme");
        let src = "fn f() {\n    div().w(px(1.0)).w(px(2.0)).rounded(px(6.0)).line_height(px(19.0)).text_size(px(19.0)).border_l_2().rounded_lg();\n}\n";
        let scan = scan_source(src, &tbl);
        let px_tokens: Vec<(Usage, Class, Option<&str>)> = scan
            .px_literals
            .iter()
            .map(|s| (s.usage, s.resolution.class, s.resolution.token.as_deref()))
            .collect();
        assert_eq!(
            px_tokens,
            vec![
                (Usage::Size, Class::Scale, Some("border::HAIRLINE")),
                (Usage::Size, Class::Dim, None),
                (Usage::Radius, Class::Legacy, Some("radius::legacy::R6")),
                (
                    Usage::LineHeight,
                    Class::Legacy,
                    Some("type_scale::legacy::LH_19"),
                ),
                (Usage::Text, Class::OffScale, None),
            ]
        );
        let helpers: Vec<(&str, &str, Class, Option<&str>)> = scan
            .helpers
            .iter()
            .map(|h| {
                (
                    h.name.as_str(),
                    h.method,
                    h.resolution.class,
                    h.resolution.token.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            helpers,
            vec![
                (
                    "border_l_2",
                    "border_l",
                    Class::Scale,
                    Some("border::THICK"),
                ),
                (
                    "rounded_lg",
                    "rounded",
                    Class::Legacy,
                    Some("radius::legacy::R8"),
                ),
            ]
        );
    }

    #[test]
    fn ignores_range_calls_and_leading_zero_border_helpers() {
        let tbl = table();
        let src = "fn f() {\n    let _ = 0..p_2();\n    let _ = ..gap(px(8.0));\n    div().border_02();\n}\n";
        let scan = scan_source(src, &tbl);
        assert!(scan.helpers.is_empty());
        assert_eq!(scan.px_literals.len(), 1);
        assert_eq!(scan.px_literals[0].usage, Usage::Other);
    }
}
