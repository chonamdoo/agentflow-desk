use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use proc_macro2::Span;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

use crate::Violation;
use crate::lexer::{ByteRange, LexedFile};
use crate::rules::{is_gpui_ui_crate_src_path, is_test_path};
use crate::text::is_word_start;

pub const RULE_ID: &str = "gpui-direct-design-value";

const SSOT_EXEMPT_PATHS: [&str; 7] = [
    "experiments/desk-gpui/crates/desk-gpui/src/theme.rs",
    "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs",
    "experiments/desk-gpui/crates/desk-gpui/src/generated_spacing.rs",
    "experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs",
    "experiments/desk-gpui/crates/desk-gpui/src/generated_tokens.rs",
    "experiments/desk-gpui/crates/desk-ui-kit/src/generated_tokens.rs",
    "experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs",
];
const EXEMPT_DIR_PREFIXES: [&str; 2] = [
    "experiments/desk-gpui/crates/desk-gpui/src/ui_components/",
    "experiments/desk-gpui/crates/desk-gpui/src/gallery/",
];
const DESIGN_TOKENS_PATHS: [&str; 2] = [
    "experiments/desk-gpui/crates/desk-gpui/src/design_tokens.rs",
    "experiments/desk-gpui/crates/desk-ui-kit/src/design_tokens.rs",
];
const DIM_MODULE: &str = "dim";

const DESIGN_ARG_CALLS: [&str; 8] = [
    "px",
    "rems",
    "Rems",
    "text_size",
    "line_height",
    "opacity",
    "size",
    "point",
];
const CONVERSION_CALL: &str = "from";
const CONVERSION_TYPE: &str = "Pixels";
const CONVERSION_LABEL: &str = "Pixels::from";
const COLOR_CALLS: [&str; 4] = ["rgb", "rgba", "hsl", "hsla"];
const COLOR_STRUCTS: [&str; 2] = ["Rgba", "Hsla"];
const RATIO_CALL: &str = "relative";
const FRAME_INDEX_METHOD: &str = "size";
const GPUI_PATH_SEGMENT: &str = "gpui";
const LOCAL_PATH_SEGMENTS: [&str; 2] = ["Self", "self"];
const UNNAMED_CONST: &str = "_";
const TYPE_POSITION_KEYWORDS: [&str; 5] = ["impl", "for", "struct", "enum", "trait"];
const ARRAY_EXPRESSION_KEYWORDS: [&str; 12] = [
    "return", "break", "in", "if", "else", "match", "while", "yield", "mut", "move", "let", "for",
];
const SMALL_INTEGER_MAX: u32 = 255;
const MATCHES_MACRO: &str = "matches!";
const MATCHES_IDENT: &str = "matches";
const MACRO_RULES_IDENT: &str = "macro_rules";
const REPEAT_MACROS: [&str; 2] = ["vec", "smallvec"];

const BOX_PREFIXES: [&str; 29] = [
    "p", "pt", "pb", "px", "py", "pl", "pr", "m", "mt", "mb", "mx", "my", "ml", "mr", "inset",
    "top", "bottom", "left", "right", "w", "h", "size", "min_w", "min_h", "max_w", "max_h", "gap",
    "gap_x", "gap_y",
];
const CORNER_PREFIXES: [&str; 9] = [
    "rounded",
    "rounded_t",
    "rounded_b",
    "rounded_r",
    "rounded_l",
    "rounded_tl",
    "rounded_tr",
    "rounded_bl",
    "rounded_br",
];
const CORNER_VALUE_SUFFIXES: [&str; 7] = ["xs", "sm", "md", "lg", "xl", "2xl", "3xl"];
const BORDER_PREFIXES: [&str; 7] = [
    "border", "border_t", "border_b", "border_r", "border_l", "border_x", "border_y",
];
const TEXT_SIZE_HELPERS: [&str; 7] = [
    "text_xs",
    "text_sm",
    "text_base",
    "text_lg",
    "text_xl",
    "text_2xl",
    "text_3xl",
];
const NUMERIC_SUFFIXES: [&str; 12] = [
    "f32", "f64", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    P1,
    P2,
    P3,
    P4,
}

impl Pattern {
    pub const ALL: [Pattern; 4] = [Pattern::P1, Pattern::P2, Pattern::P3, Pattern::P4];

    pub fn label(self) -> &'static str {
        match self {
            Pattern::P1 => "P1",
            Pattern::P2 => "P2",
            Pattern::P3 => "P3",
            Pattern::P4 => "P4",
        }
    }
}

pub type PatternCounts = [usize; 4];

struct Finding {
    pattern: Pattern,
    line: usize,
    trigger_lines: Vec<usize>,
    color_call: Option<usize>,
    message: String,
}

struct ConstDef {
    keyword_line: usize,
    literals: Vec<InitLiteral>,
}

#[derive(Clone, Copy)]
struct InitLiteral {
    line: usize,
    nonzero: bool,
    operand: bool,
    small_integer: bool,
}

impl InitLiteral {
    fn counts(&self, is_color: bool) -> bool {
        if is_color {
            !(self.operand && self.small_integer)
        } else {
            self.nonzero && !self.operand
        }
    }
}

#[derive(Clone, Copy)]
enum Terminator {
    Assign,
    Colon,
    Arrow,
    Guard,
    Bar,
    In,
}

#[derive(Clone, Copy)]
enum Frame {
    Design {
        call: &'static str,
        method: bool,
        open: usize,
        open_line: usize,
    },
    Color {
        call: &'static str,
        open: usize,
        open_line: usize,
    },
    Ratio,
    Index,
    Array,
    Block,
    Other,
}

enum Context {
    Design {
        call: &'static str,
        method: bool,
        open: usize,
        open_line: usize,
    },
    Color {
        call: &'static str,
        open: usize,
        open_line: usize,
    },
    Allowed,
    Free,
}

struct MatchesArgs {
    expr: syn::Expr,
    pat: syn::Pat,
    guard: Option<syn::Expr>,
}

impl Parse for MatchesArgs {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let expr: syn::Expr = input.parse()?;
        input.parse::<syn::Token![,]>()?;
        let pat = syn::Pat::parse_multi_with_leading_vert(input)?;
        let guard = if input.peek(syn::Token![if]) {
            input.parse::<syn::Token![if]>()?;
            Some(input.parse::<syn::Expr>()?)
        } else {
            None
        };
        if input.peek(syn::Token![,]) {
            input.parse::<syn::Token![,]>()?;
        }
        if !input.is_empty() {
            return Err(input.error("unexpected trailing tokens"));
        }
        Ok(Self { expr, pat, guard })
    }
}

struct MacroRepeat {
    elem: syn::Expr,
    _semi: syn::Token![;],
    len: syn::Expr,
}

impl Parse for MacroRepeat {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let elem: syn::Expr = input.parse()?;
        let _semi: syn::Token![;] = input.parse()?;
        let len: syn::Expr = input.parse()?;
        if !input.is_empty() {
            return Err(input.error("unexpected trailing tokens"));
        }
        Ok(Self { elem, _semi, len })
    }
}

pub fn is_direct_design_value_target(path: &str) -> bool {
    if !is_gpui_ui_crate_src_path(path) || is_test_path(path) {
        return false;
    }
    !(SSOT_EXEMPT_PATHS.contains(&path)
        || EXEMPT_DIR_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix)))
}

pub fn check_gpui_direct_design_values(
    path: &str,
    lexed: &LexedFile,
    lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if lines.is_empty() {
        return;
    }
    let Some(findings) = collect_findings(path, lexed) else {
        return;
    };

    let mut reported_color_calls = BTreeSet::new();
    for finding in findings {
        if !finding.trigger_lines.iter().any(|l| lines.contains(l)) {
            continue;
        }
        if finding
            .color_call
            .is_none_or(|open| reported_color_calls.insert(open))
        {
            violations.push(Violation {
                path: path.to_string(),
                line: finding.line,
                rule: RULE_ID,
                message: finding.message,
            });
        }
    }
}

pub fn count_gpui_direct_design_values(path: &str, lexed: &LexedFile) -> Option<PatternCounts> {
    let findings = collect_findings(path, lexed)?;
    let mut counts = [0; 4];
    let mut counted_color_calls = BTreeSet::new();
    for finding in findings {
        if finding
            .color_call
            .is_none_or(|open| counted_color_calls.insert((open, finding.pattern as usize)))
        {
            counts[finding.pattern as usize] += 1;
        }
    }
    Some(counts)
}

fn collect_findings(path: &str, lexed: &LexedFile) -> Option<Vec<Finding>> {
    if !is_direct_design_value_target(path) {
        return None;
    }
    let is_design_tokens = DESIGN_TOKENS_PATHS.contains(&path);
    let mut exempt = lexed.test_ranges.clone();
    if is_design_tokens {
        exempt.extend(module_body_range(&lexed.code_no_strings, DIM_MODULE));
    }
    let scan = Scan {
        lexed,
        exempt,
        is_design_tokens,
    };

    let mut findings = Vec::new();
    match syn::parse_file(&lexed.normalized_source) {
        Ok(file) => scan.collect_values_syn(&file, &mut findings),
        Err(_) => scan.collect_values_heuristic(&mut findings),
    }
    scan.collect_value_helpers(&mut findings);
    Some(findings)
}

struct Scan<'a> {
    lexed: &'a LexedFile,
    exempt: Vec<ByteRange>,
    is_design_tokens: bool,
}

impl Scan<'_> {
    fn is_exempt(&self, offset: usize) -> bool {
        self.exempt.iter().any(|r| r.contains_offset(offset))
    }

    fn is_exempt_span(&self, span: Span) -> bool {
        self.is_exempt(span.byte_range().start)
    }

    fn line(&self, offset: usize) -> usize {
        self.lexed.line_of_offset(offset)
    }

    fn collect_values_syn(&self, file: &syn::File, findings: &mut Vec<Finding>) {
        let mut const_collector = SynConstCollector {
            scan: self,
            consts: BTreeMap::new(),
        };
        const_collector.visit_file(file);
        let mut visitor = SynValueVisitor {
            scan: self,
            consts: &const_collector.consts,
            stack: Vec::new(),
            findings,
            flag_color_struct_pats: false,
        };
        visitor.visit_file(file);
    }

    fn collect_values_heuristic(&self, findings: &mut Vec<Finding>) {
        let code = self.lexed.code_no_strings.as_str();
        let consts = self.literal_initialized_consts(code, 0..code.len());
        self.collect_values_heuristic_in_range(0..code.len(), &[], &consts, findings);
    }

    fn collect_values_heuristic_in_range(
        &self,
        range: Range<usize>,
        initial_stack: &[Frame],
        consts: &BTreeMap<String, Vec<ConstDef>>,
        findings: &mut Vec<Finding>,
    ) {
        let code = self.lexed.code_no_strings.as_str();
        let bytes = code.as_bytes();
        let mut stack = initial_stack.to_vec();
        let base_depth = stack.len();
        let end_limit = range.end.min(bytes.len());
        let mut i = range.start.min(end_limit);
        while i < end_limit {
            let b = bytes[i];
            match b {
                b'(' => stack.push(classify_call(self.lexed, code, i)),
                b'[' => stack.push(classify_bracket(code, i)),
                b'{' => stack.push(Frame::Block),
                b')' | b']' | b'}' => {
                    if stack.len() > base_depth {
                        stack.pop();
                    }
                }
                _ => {}
            }
            if b.is_ascii_digit() && is_word_start(bytes, i) {
                let end = numeric_literal_end(bytes, i).min(end_limit);
                self.check_literal_heuristic(code, i, end, &stack, findings);
                i = end;
                continue;
            }
            if is_ident_start(b) && is_word_start(bytes, i) {
                let end = ident_end(bytes, i).min(end_limit);
                self.check_identifier_heuristic(code, i, end, &stack, consts, findings);
                i = end;
                continue;
            }
            i += 1;
        }
    }

    fn record_literal_finding(
        &self,
        literal: &str,
        line: usize,
        is_operand: bool,
        is_frame_index: bool,
        stack: &[Frame],
        findings: &mut Vec<Finding>,
    ) {
        let context = context(stack);
        let is_color = matches!(context, Context::Color { .. });
        if is_operand && (!is_color || is_small_integer(literal)) {
            return;
        }
        match context {
            Context::Design {
                call, open_line, ..
            } => {
                if is_zero_literal(literal) || is_frame_index {
                    return;
                }
                findings.push(Finding {
                    pattern: Pattern::P1,
                    line,
                    trigger_lines: vec![line, open_line],
                    color_call: None,
                    message: format!(
                        "P1 numeric literal `{literal}` inside `{call}(...)`; use a theme.rs scale or design_tokens.rs token"
                    ),
                });
            }
            Context::Color {
                call,
                open,
                open_line,
            } => {
                findings.push(Finding {
                    pattern: Pattern::P3,
                    line,
                    trigger_lines: vec![line, open_line],
                    color_call: Some(open),
                    message: format!(
                        "P3 raw color literal `{literal}` inside `{call}(...)`; use a ThemePalette color from theme.rs"
                    ),
                });
            }
            Context::Allowed => {}
            Context::Free => {
                if self.is_design_tokens && !is_zero_literal(literal) {
                    findings.push(Finding {
                        pattern: Pattern::P2,
                        line,
                        trigger_lines: vec![line],
                        color_call: None,
                        message: format!(
                            "P2 numeric literal `{literal}` in design_tokens.rs outside `mod dim`; reference a theme.rs scale"
                        ),
                    });
                }
            }
        }
    }

    fn record_const_ref_finding(
        &self,
        name: &str,
        line: usize,
        is_operand: bool,
        stack: &[Frame],
        consts: &BTreeMap<String, Vec<ConstDef>>,
        findings: &mut Vec<Finding>,
    ) {
        let Some(defs) = consts.get(name) else {
            return;
        };
        let (call, open, open_line, is_color) = match context(stack) {
            Context::Design {
                call,
                open,
                open_line,
                ..
            } => (call, open, open_line, false),
            Context::Color {
                call,
                open,
                open_line,
            } => (call, open, open_line, true),
            _ => return,
        };
        let counted: Vec<(usize, Vec<InitLiteral>)> = defs
            .iter()
            .map(|def| {
                let literals = def
                    .literals
                    .iter()
                    .copied()
                    .filter(|literal| literal.counts(is_color))
                    .collect::<Vec<_>>();
                (def.keyword_line, literals)
            })
            .filter(|(_, literals)| !literals.is_empty())
            .collect();
        if counted.is_empty() {
            return;
        }
        let small_only = counted
            .iter()
            .all(|(_, literals)| literals.iter().all(|literal| literal.small_integer));
        if is_operand && (!is_color || small_only) {
            return;
        }
        let mut trigger_lines = vec![line, open_line];
        for (keyword_line, literals) in &counted {
            trigger_lines.push(*keyword_line);
            trigger_lines.extend(literals.iter().map(|literal| literal.line));
        }
        findings.push(Finding {
            pattern: Pattern::P2,
            line,
            trigger_lines,
            color_call: is_color.then_some(open),
            message: format!(
                "P2 local constant `{name}` holds a numeric literal and is used inside `{call}(...)`; move the value to theme.rs or design_tokens.rs"
            ),
        });
    }

    fn record_color_struct_finding(&self, name: &str, line: usize, findings: &mut Vec<Finding>) {
        findings.push(Finding {
            pattern: Pattern::P3,
            line,
            trigger_lines: vec![line],
            color_call: None,
            message: format!(
                "P3 raw color struct literal `{name} {{ .. }}`; use a ThemePalette color from theme.rs"
            ),
        });
    }

    fn check_literal_heuristic(
        &self,
        code: &str,
        start: usize,
        end: usize,
        stack: &[Frame],
        findings: &mut Vec<Finding>,
    ) {
        let bytes = code.as_bytes();
        let literal = &code[start..end];
        if self.is_exempt(start)
            || is_tuple_field(bytes, start)
            || is_array_length(bytes, start, stack)
        {
            return;
        }
        let is_frame_index = matches!(
            context(stack),
            Context::Design {
                call,
                method: true,
                open,
                ..
            } if call == FRAME_INDEX_METHOD && is_sole_argument(bytes, open, start, end)
        );
        self.record_literal_finding(
            literal,
            self.line(start),
            is_non_value_operand(bytes, start, end),
            is_frame_index,
            stack,
            findings,
        );
    }

    fn check_identifier_heuristic(
        &self,
        code: &str,
        start: usize,
        end: usize,
        stack: &[Frame],
        consts: &BTreeMap<String, Vec<ConstDef>>,
        findings: &mut Vec<Finding>,
    ) {
        if self.is_exempt(start) {
            return;
        }
        let bytes = code.as_bytes();
        let name = &code[start..end];
        let brace = skip_whitespace(bytes, end);
        if COLOR_STRUCTS.contains(&name)
            && bytes.get(brace) == Some(&b'{')
            && !is_type_position(code, start)
            && !is_struct_pattern(code, start, brace)
        {
            self.record_color_struct_finding(name, self.line(start), findings);
            return;
        }
        if !is_local_reference(code, start) {
            return;
        }
        self.record_const_ref_finding(
            name,
            self.line(start),
            is_non_value_operand(bytes, start, end),
            stack,
            consts,
            findings,
        );
    }

    fn literal_initialized_consts(
        &self,
        code: &str,
        range: Range<usize>,
    ) -> BTreeMap<String, Vec<ConstDef>> {
        let bytes = code.as_bytes();
        let mut consts: BTreeMap<String, Vec<ConstDef>> = BTreeMap::new();
        let end_limit = range.end.min(bytes.len());
        let mut i = range.start.min(end_limit);
        while i < end_limit {
            if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
                i += 1;
                continue;
            }
            let end = ident_end(bytes, i).min(end_limit);
            let keyword = &code[i..end];
            if (keyword == "const" || keyword == "static")
                && is_item_keyword(bytes, i)
                && !self.is_exempt(i)
                && let Some((name, init)) = const_name_and_initializer(code, end)
                && name != UNNAMED_CONST
            {
                consts.entry(name.to_string()).or_default().push(ConstDef {
                    keyword_line: self.line(i),
                    literals: self.initializer_literals_heuristic(code, init),
                });
            }
            i = end;
        }
        consts
    }

    fn initializer_literals_heuristic(&self, code: &str, init: Range<usize>) -> Vec<InitLiteral> {
        let bytes = code.as_bytes();
        let mut literals = Vec::new();
        let mut stack: Vec<Frame> = Vec::new();
        let end_limit = init.end.min(bytes.len());
        let mut i = init.start.min(end_limit);
        while i < end_limit {
            match bytes[i] {
                b'(' => stack.push(Frame::Other),
                b'[' => stack.push(classify_bracket(code, i)),
                b'{' => stack.push(Frame::Block),
                b')' | b']' | b'}' => {
                    stack.pop();
                }
                _ => {}
            }
            if bytes[i].is_ascii_digit() && is_word_start(bytes, i) {
                let end = numeric_literal_end(bytes, i).min(end_limit);
                let is_index = matches!(context(&stack), Context::Allowed);
                if !is_tuple_field(bytes, i) && !is_array_length(bytes, i, &stack) && !is_index {
                    let literal = &code[i..end];
                    literals.push(InitLiteral {
                        line: self.line(i),
                        nonzero: !is_zero_literal(literal),
                        operand: is_non_value_operand(bytes, i, end),
                        small_integer: is_small_integer(literal),
                    });
                }
                i = end;
                continue;
            }
            if is_ident_start(bytes[i]) {
                i = ident_end(bytes, i).min(end_limit);
                continue;
            }
            i += 1;
        }
        literals
    }

    fn collect_value_helpers(&self, findings: &mut Vec<Finding>) {
        let code = self.lexed.code_no_strings.as_str();
        let bytes = code.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
                i += 1;
                continue;
            }
            let end = ident_end(bytes, i);
            let name = &code[i..end];
            let is_method_call =
                i > 0 && bytes[i - 1] == b'.' && code[end..].trim_start().starts_with('(');
            if is_method_call && is_value_helper(name) && !self.is_exempt(i) {
                let line = self.line(i);
                findings.push(Finding {
                    pattern: Pattern::P4,
                    line,
                    trigger_lines: vec![line],
                    color_call: None,
                    message: format!(
                        "P4 gpui helper `.{name}()` carries its value in the name; use a theme.rs scale or design_tokens.rs token"
                    ),
                });
            }
            i = end;
        }
    }
}

struct SynConstCollector<'a> {
    scan: &'a Scan<'a>,
    consts: BTreeMap<String, Vec<ConstDef>>,
}

impl SynConstCollector<'_> {
    fn record_const(&mut self, ident: &syn::Ident, keyword_span: Span, expr: &syn::Expr) {
        let name = ident.to_string();
        if name == UNNAMED_CONST || self.scan.is_exempt_span(keyword_span) {
            return;
        }
        let mut collector = SynInitLiteralCollector {
            scan: self.scan,
            literals: Vec::new(),
        };
        collector.visit_expr(expr);
        self.consts.entry(name).or_default().push(ConstDef {
            keyword_line: keyword_span.start().line,
            literals: collector.literals,
        });
    }

    fn collect_heuristic_consts(&mut self, range: Range<usize>) {
        let fallback = self
            .scan
            .literal_initialized_consts(&self.scan.lexed.code_no_strings, range);
        for (name, defs) in fallback {
            self.consts.entry(name).or_default().extend(defs);
        }
    }

    fn visit_macro_tokens(&mut self, mac: &syn::Macro, is_item_pos: bool) {
        if mac.tokens.is_empty() || self.scan.is_exempt_span(mac.path.span()) {
            return;
        }
        if is_matches_macro_path(&mac.path)
            && let Ok(args) = syn::parse2::<MatchesArgs>(mac.tokens.clone())
        {
            self.visit_expr(&args.expr);
            if let Some(guard) = &args.guard {
                self.visit_expr(guard);
            }
            return;
        }
        if is_item_pos && let Ok(file) = syn::parse2::<syn::File>(mac.tokens.clone()) {
            self.visit_file(&file);
            return;
        }
        if is_repeat_macro(mac)
            && let Ok(repeat) = syn::parse2::<MacroRepeat>(mac.tokens.clone())
        {
            self.visit_expr(&repeat.elem);
            self.visit_expr(&repeat.len);
            return;
        }
        if let Ok(exprs) =
            Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated.parse2(mac.tokens.clone())
        {
            for expr in &exprs {
                self.visit_expr(expr);
            }
            return;
        }
        if let Ok(stmts) = syn::Block::parse_within.parse2(mac.tokens.clone()) {
            for stmt in &stmts {
                self.visit_stmt(stmt);
            }
            return;
        }
        if let Some(range) = macro_inner_byte_range(mac) {
            self.collect_heuristic_consts(range);
        }
    }
}

impl<'ast> Visit<'ast> for SynConstCollector<'_> {
    fn visit_attribute(&mut self, _attr: &'ast syn::Attribute) {}
    fn visit_type(&mut self, _ty: &'ast syn::Type) {}
    fn visit_generics(&mut self, _generics: &'ast syn::Generics) {}

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if has_cfg_test(&item.attrs)
            || self.scan.is_exempt_span(item.mod_token.span)
            || (self.scan.is_design_tokens && item.ident == DIM_MODULE)
        {
            return;
        }
        visit::visit_item_mod(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.sig.fn_token.span) {
            return;
        }
        self.visit_block(&item.block);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.sig.fn_token.span) {
            return;
        }
        self.visit_block(&item.block);
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.sig.fn_token.span) {
            return;
        }
        if let Some(block) = &item.default {
            self.visit_block(block);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.impl_token.span) {
            return;
        }
        for impl_item in &item.items {
            self.visit_impl_item(impl_item);
        }
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.trait_token.span) {
            return;
        }
        for trait_item in &item.items {
            self.visit_trait_item(trait_item);
        }
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        if has_cfg_test(&item.attrs) {
            return;
        }
        self.record_const(&item.ident, item.const_token.span, &item.expr);
        self.visit_expr(&item.expr);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if has_cfg_test(&item.attrs) {
            return;
        }
        self.record_const(&item.ident, item.static_token.span, &item.expr);
        self.visit_expr(&item.expr);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        if has_cfg_test(&item.attrs) {
            return;
        }
        self.record_const(&item.ident, item.const_token.span, &item.expr);
        self.visit_expr(&item.expr);
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        if has_cfg_test(&item.attrs) {
            return;
        }
        if let Some((_, expr)) = &item.default {
            self.record_const(&item.ident, item.const_token.span, expr);
            self.visit_expr(expr);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
        match stmt {
            syn::Stmt::Local(local) if has_cfg_test(&local.attrs) => {}
            syn::Stmt::Macro(stmt_macro) => {
                if !has_cfg_test(&stmt_macro.attrs) {
                    self.visit_macro_tokens(&stmt_macro.mac, false);
                }
            }
            syn::Stmt::Expr(expr, _) if has_cfg_test(expr_attrs(expr)) => {}
            _ => visit::visit_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        if has_cfg_test(expr_attrs(expr)) {
            return;
        }
        match expr {
            syn::Expr::Macro(expr_macro) => self.visit_macro_tokens(&expr_macro.mac, false),
            syn::Expr::Match(expr_match) => {
                self.visit_expr(&expr_match.expr);
                for arm in &expr_match.arms {
                    if !has_cfg_test(&arm.attrs) {
                        if let Some((_, guard)) = &arm.guard {
                            self.visit_expr(guard);
                        }
                        self.visit_expr(&arm.body);
                    }
                }
            }
            _ => visit::visit_expr(self, expr),
        }
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.mac.path.span()) {
            return;
        }
        if is_macro_rules(&item.mac) {
            if let Some(range) = macro_inner_byte_range(&item.mac) {
                self.collect_heuristic_consts(range);
            }
            return;
        }
        self.visit_macro_tokens(&item.mac, true);
    }
}

struct SynInitLiteralCollector<'a> {
    scan: &'a Scan<'a>,
    literals: Vec<InitLiteral>,
}

impl SynInitLiteralCollector<'_> {
    fn record_lit(&mut self, lit: &syn::Lit, is_operand: bool) {
        let Some(text) = numeric_lit_text(lit) else {
            return;
        };
        self.literals.push(InitLiteral {
            line: lit.span().start().line,
            nonzero: !is_zero_literal(&text),
            operand: is_operand,
            small_integer: is_small_integer(&text),
        });
    }

    fn visit_expr_in_position(&mut self, expr: &syn::Expr, is_operand: bool) {
        match expr {
            syn::Expr::Lit(expr_lit) => self.record_lit(&expr_lit.lit, is_operand),
            syn::Expr::Paren(paren) => self.visit_expr_in_position(&paren.expr, is_operand),
            syn::Expr::Group(group) => self.visit_expr_in_position(&group.expr, is_operand),
            syn::Expr::Unary(unary) => self.visit_expr_in_position(&unary.expr, is_operand),
            syn::Expr::Reference(reference) => {
                self.visit_expr_in_position(&reference.expr, is_operand);
            }
            syn::Expr::Cast(cast) => self.visit_expr_in_position(&cast.expr, is_operand),
            syn::Expr::Binary(bin) if is_comparison_op(&bin.op) => {
                self.visit_expr_in_position(&bin.left, true);
                self.visit_expr_in_position(&bin.right, true);
            }
            syn::Expr::Range(range) => {
                if let Some(start) = &range.start {
                    self.visit_expr_in_position(start, true);
                }
                if let Some(end) = &range.end {
                    self.visit_expr_in_position(end, true);
                }
            }
            syn::Expr::Index(index) => self.visit_expr(&index.expr),
            syn::Expr::Repeat(repeat) => self.visit_expr(&repeat.expr),
            syn::Expr::Macro(expr_macro) => self.visit_macro_tokens(&expr_macro.mac),
            _ => visit::visit_expr(self, expr),
        }
    }

    fn visit_macro_tokens(&mut self, mac: &syn::Macro) {
        if mac.tokens.is_empty() {
            return;
        }
        if is_matches_macro_path(&mac.path)
            && let Ok(args) = syn::parse2::<MatchesArgs>(mac.tokens.clone())
        {
            self.visit_expr(&args.expr);
            self.visit_pat(&args.pat);
            if let Some(guard) = &args.guard {
                self.visit_expr(guard);
            }
            return;
        }
        if is_repeat_macro(mac)
            && let Ok(repeat) = syn::parse2::<MacroRepeat>(mac.tokens.clone())
        {
            self.visit_expr(&repeat.elem);
            return;
        }
        if let Ok(exprs) =
            Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated.parse2(mac.tokens.clone())
        {
            for expr in &exprs {
                self.visit_expr(expr);
            }
            return;
        }
        if let Ok(stmts) = syn::Block::parse_within.parse2(mac.tokens.clone()) {
            for stmt in &stmts {
                self.visit_stmt(stmt);
            }
            return;
        }
        if let Some(range) = macro_inner_byte_range(mac) {
            self.literals.extend(
                self.scan
                    .initializer_literals_heuristic(&self.scan.lexed.code_no_strings, range),
            );
        }
    }
}

impl<'ast> Visit<'ast> for SynInitLiteralCollector<'_> {
    fn visit_attribute(&mut self, _attr: &'ast syn::Attribute) {}
    fn visit_type(&mut self, _ty: &'ast syn::Type) {}
    fn visit_generics(&mut self, _generics: &'ast syn::Generics) {}

    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        self.visit_expr_in_position(expr, false);
    }

    fn visit_pat(&mut self, pat: &'ast syn::Pat) {
        match pat {
            syn::Pat::Lit(lit) => self.record_lit(&lit.lit, true),
            syn::Pat::Range(range) => {
                if let Some(start) = &range.start {
                    self.visit_expr_in_position(start, true);
                }
                if let Some(end) = &range.end {
                    self.visit_expr_in_position(end, true);
                }
            }
            _ => visit::visit_pat(self, pat),
        }
    }
}

struct SynValueVisitor<'a> {
    scan: &'a Scan<'a>,
    consts: &'a BTreeMap<String, Vec<ConstDef>>,
    stack: Vec<Frame>,
    findings: &'a mut Vec<Finding>,
    flag_color_struct_pats: bool,
}

impl SynValueVisitor<'_> {
    fn visit_expr_in_position(&mut self, expr: &syn::Expr, is_operand: bool) {
        if has_cfg_test(expr_attrs(expr)) {
            return;
        }
        match expr {
            syn::Expr::Lit(expr_lit) => self.check_lit(&expr_lit.lit, is_operand),
            syn::Expr::Path(expr_path) => {
                self.check_const_path(expr_path, is_operand);
                self.visit_path_const_args(&expr_path.path);
            }
            syn::Expr::Struct(expr_struct) => {
                self.visit_path_const_args(&expr_struct.path);
                if let Some(last) = expr_struct.path.segments.last() {
                    let name = last.ident.to_string();
                    if COLOR_STRUCTS.contains(&name.as_str())
                        && !self.scan.is_exempt_span(last.ident.span())
                    {
                        self.scan.record_color_struct_finding(
                            &name,
                            last.ident.span().start().line,
                            self.findings,
                        );
                    }
                }
                for field in &expr_struct.fields {
                    self.visit_expr(&field.expr);
                }
                if let Some(rest) = &expr_struct.rest {
                    self.visit_expr(rest);
                }
            }
            syn::Expr::Assign(assign) => {
                self.visit_assign_lhs(&assign.left);
                self.visit_expr(&assign.right);
            }
            syn::Expr::Call(call) => {
                self.visit_expr(&call.func);
                let frame = classify_syn_call(call);
                if let Some(f) = frame {
                    self.stack.push(f);
                }
                for arg in &call.args {
                    self.visit_expr(arg);
                }
                if frame.is_some() {
                    self.stack.pop();
                }
            }
            syn::Expr::MethodCall(method_call) => {
                self.visit_expr(&method_call.receiver);
                if let Some(turbofish) = &method_call.turbofish {
                    self.visit_angle_bracketed_const_args(&turbofish.args);
                }
                let name = method_call.method.to_string();
                if name == FRAME_INDEX_METHOD
                    && method_call.args.len() == 1
                    && is_direct_numeric_lit(&method_call.args[0])
                {
                    return;
                }
                let frame = classify_syn_method_call(method_call, &name);
                if let Some(f) = frame {
                    self.stack.push(f);
                }
                for arg in &method_call.args {
                    self.visit_expr(arg);
                }
                if frame.is_some() {
                    self.stack.pop();
                }
            }
            syn::Expr::Index(index) => {
                self.visit_expr(&index.expr);
                self.stack.push(Frame::Index);
                self.visit_expr(&index.index);
                self.stack.pop();
            }
            syn::Expr::Repeat(repeat) => {
                self.visit_expr(&repeat.expr);
                self.stack.push(Frame::Index);
                self.visit_expr(&repeat.len);
                self.stack.pop();
            }
            syn::Expr::Binary(bin) if is_comparison_op(&bin.op) => {
                self.visit_expr_in_position(&bin.left, true);
                self.visit_expr_in_position(&bin.right, true);
            }
            syn::Expr::Range(range) => {
                if let Some(start) = &range.start {
                    self.visit_expr_in_position(start, true);
                }
                if let Some(end) = &range.end {
                    self.visit_expr_in_position(end, true);
                }
            }
            syn::Expr::Paren(paren) => self.visit_expr_in_position(&paren.expr, is_operand),
            syn::Expr::Group(group) => self.visit_expr_in_position(&group.expr, is_operand),
            syn::Expr::Unary(unary) => self.visit_expr_in_position(&unary.expr, is_operand),
            syn::Expr::Reference(reference) => {
                self.visit_expr_in_position(&reference.expr, is_operand);
            }
            syn::Expr::Cast(cast) => self.visit_expr_in_position(&cast.expr, is_operand),
            syn::Expr::Macro(expr_macro) => self.visit_macro_tokens(&expr_macro.mac, false),
            syn::Expr::Closure(closure) => {
                for input in &closure.inputs {
                    self.visit_pat(input);
                }
                self.visit_expr(&closure.body);
            }
            syn::Expr::Match(expr_match) => {
                self.visit_expr(&expr_match.expr);
                for arm in &expr_match.arms {
                    if has_cfg_test(&arm.attrs) {
                        continue;
                    }
                    self.visit_pat(&arm.pat);
                    if let Some((_, guard)) = &arm.guard {
                        self.visit_expr(guard);
                    }
                    self.visit_expr(&arm.body);
                }
            }
            syn::Expr::Let(expr_let) => {
                self.visit_pat(&expr_let.pat);
                self.visit_expr(&expr_let.expr);
            }
            syn::Expr::ForLoop(for_loop) => {
                self.visit_pat(&for_loop.pat);
                self.visit_expr(&for_loop.expr);
                self.visit_block(&for_loop.body);
            }
            _ => visit::visit_expr(self, expr),
        }
    }

    fn visit_assign_lhs(&mut self, expr: &syn::Expr) {
        match expr {
            syn::Expr::Struct(expr_struct) => {
                for field in &expr_struct.fields {
                    self.visit_assign_lhs(&field.expr);
                }
            }
            syn::Expr::Tuple(tuple) => {
                for elem in &tuple.elems {
                    self.visit_assign_lhs(elem);
                }
            }
            syn::Expr::Array(array) => {
                for elem in &array.elems {
                    self.visit_assign_lhs(elem);
                }
            }
            syn::Expr::Paren(paren) => self.visit_assign_lhs(&paren.expr),
            syn::Expr::Group(group) => self.visit_assign_lhs(&group.expr),
            syn::Expr::Call(call) if is_uppercase_path_expr(&call.func) => {
                for arg in &call.args {
                    self.visit_assign_lhs(arg);
                }
            }
            _ => self.visit_expr(expr),
        }
    }

    fn check_lit(&mut self, lit: &syn::Lit, is_operand: bool) {
        if self.scan.is_exempt_span(lit.span()) {
            return;
        }
        let Some(text) = numeric_lit_text(lit) else {
            return;
        };
        self.scan.record_literal_finding(
            &text,
            lit.span().start().line,
            is_operand,
            false,
            &self.stack,
            self.findings,
        );
    }

    fn check_const_path(&mut self, expr_path: &syn::ExprPath, is_operand: bool) {
        let Some((name, span)) = local_const_ref(expr_path) else {
            return;
        };
        if self.scan.is_exempt_span(span) {
            return;
        }
        self.scan.record_const_ref_finding(
            &name,
            span.start().line,
            is_operand,
            &self.stack,
            self.consts,
            self.findings,
        );
    }

    fn visit_path_const_args(&mut self, path: &syn::Path) {
        for segment in &path.segments {
            if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
                self.visit_angle_bracketed_const_args(&args.args);
            }
        }
    }

    fn visit_angle_bracketed_const_args(
        &mut self,
        args: &Punctuated<syn::GenericArgument, syn::Token![,]>,
    ) {
        for arg in args {
            if let syn::GenericArgument::Const(expr) = arg {
                self.visit_expr(expr);
            }
        }
    }

    fn visit_macro_tokens(&mut self, mac: &syn::Macro, is_item_pos: bool) {
        if mac.tokens.is_empty() || self.scan.is_exempt_span(mac.path.span()) {
            return;
        }
        if is_matches_macro_path(&mac.path)
            && let Ok(args) = syn::parse2::<MatchesArgs>(mac.tokens.clone())
        {
            self.visit_expr(&args.expr);
            self.visit_pat(&args.pat);
            if let Some(guard) = &args.guard {
                self.visit_expr(guard);
            }
            return;
        }
        if is_item_pos && let Ok(file) = syn::parse2::<syn::File>(mac.tokens.clone()) {
            self.visit_file(&file);
            return;
        }
        if is_repeat_macro(mac)
            && let Ok(repeat) = syn::parse2::<MacroRepeat>(mac.tokens.clone())
        {
            self.visit_expr(&repeat.elem);
            self.stack.push(Frame::Index);
            self.visit_expr(&repeat.len);
            self.stack.pop();
            return;
        }
        if let Ok(exprs) =
            Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated.parse2(mac.tokens.clone())
        {
            for expr in &exprs {
                self.visit_expr(expr);
            }
            return;
        }
        if let Ok(stmts) = syn::Block::parse_within.parse2(mac.tokens.clone()) {
            for stmt in &stmts {
                self.visit_stmt(stmt);
            }
            return;
        }
        if let Some(range) = macro_inner_byte_range(mac) {
            self.scan.collect_values_heuristic_in_range(
                range,
                &self.stack,
                self.consts,
                self.findings,
            );
        }
    }
}

impl<'ast> Visit<'ast> for SynValueVisitor<'_> {
    fn visit_attribute(&mut self, _attr: &'ast syn::Attribute) {}
    fn visit_type(&mut self, _ty: &'ast syn::Type) {}
    fn visit_generics(&mut self, _generics: &'ast syn::Generics) {}
    fn visit_item_struct(&mut self, _item: &'ast syn::ItemStruct) {}
    fn visit_item_union(&mut self, _item: &'ast syn::ItemUnion) {}
    fn visit_item_type(&mut self, _item: &'ast syn::ItemType) {}
    fn visit_item_use(&mut self, _item: &'ast syn::ItemUse) {}
    fn visit_item_extern_crate(&mut self, _item: &'ast syn::ItemExternCrate) {}
    fn visit_item_foreign_mod(&mut self, _item: &'ast syn::ItemForeignMod) {}

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if has_cfg_test(&item.attrs)
            || self.scan.is_exempt_span(item.mod_token.span)
            || (self.scan.is_design_tokens && item.ident == DIM_MODULE)
        {
            return;
        }
        visit::visit_item_mod(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.sig.fn_token.span) {
            return;
        }
        for input in &item.sig.inputs {
            self.visit_fn_arg(input);
        }
        self.visit_block(&item.block);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.sig.fn_token.span) {
            return;
        }
        for input in &item.sig.inputs {
            self.visit_fn_arg(input);
        }
        self.visit_block(&item.block);
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.sig.fn_token.span) {
            return;
        }
        for input in &item.sig.inputs {
            self.visit_fn_arg(input);
        }
        if let Some(block) = &item.default {
            self.visit_block(block);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.impl_token.span) {
            return;
        }
        for impl_item in &item.items {
            self.visit_impl_item(impl_item);
        }
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.trait_token.span) {
            return;
        }
        for trait_item in &item.items {
            self.visit_trait_item(trait_item);
        }
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.const_token.span) {
            return;
        }
        self.visit_expr(&item.expr);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.static_token.span) {
            return;
        }
        self.visit_expr(&item.expr);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.const_token.span) {
            return;
        }
        self.visit_expr(&item.expr);
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        if has_cfg_test(&item.attrs) || self.scan.is_exempt_span(item.const_token.span) {
            return;
        }
        if let Some((_, expr)) = &item.default {
            self.visit_expr(expr);
        }
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if has_cfg_test(&item.attrs) {
            return;
        }
        if is_macro_rules(&item.mac) {
            if !self.scan.is_exempt_span(item.mac.path.span())
                && let Some(range) = macro_inner_byte_range(&item.mac)
            {
                self.scan.collect_values_heuristic_in_range(
                    range,
                    &self.stack,
                    self.consts,
                    self.findings,
                );
            }
            return;
        }
        self.visit_macro_tokens(&item.mac, true);
    }

    fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
        match stmt {
            syn::Stmt::Local(local) => {
                if has_cfg_test(&local.attrs) {
                    return;
                }
                visit::visit_local(self, local);
            }
            syn::Stmt::Macro(stmt_macro) => {
                if has_cfg_test(&stmt_macro.attrs) {
                    return;
                }
                self.visit_macro_tokens(&stmt_macro.mac, false);
            }
            _ => visit::visit_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        self.visit_expr_in_position(expr, false);
    }

    fn visit_pat(&mut self, pat: &'ast syn::Pat) {
        match pat {
            syn::Pat::Struct(pat_struct) => {
                if self.flag_color_struct_pats
                    && let Some(last) = pat_struct.path.segments.last()
                {
                    let name = last.ident.to_string();
                    if COLOR_STRUCTS.contains(&name.as_str())
                        && !self.scan.is_exempt_span(last.ident.span())
                    {
                        self.scan.record_color_struct_finding(
                            &name,
                            last.ident.span().start().line,
                            self.findings,
                        );
                    }
                }
                for field in &pat_struct.fields {
                    self.visit_pat(&field.pat);
                }
            }
            syn::Pat::TupleStruct(ts) => {
                let is_type_ctor = ts
                    .path
                    .segments
                    .last()
                    .is_some_and(|seg| is_uppercase_ident(&seg.ident));
                let prev = self.flag_color_struct_pats;
                if !is_type_ctor {
                    self.flag_color_struct_pats = true;
                }
                for elem in &ts.elems {
                    self.visit_pat(elem);
                }
                self.flag_color_struct_pats = prev;
            }
            syn::Pat::Ident(pat_ident) => {
                if matches!(context(&self.stack), Context::Color { .. })
                    && pat_ident.by_ref.is_none()
                    && pat_ident.mutability.is_none()
                    && pat_ident.subpat.is_none()
                    && !self.scan.is_exempt_span(pat_ident.ident.span())
                {
                    self.scan.record_const_ref_finding(
                        &pat_ident.ident.to_string(),
                        pat_ident.ident.span().start().line,
                        true,
                        &self.stack,
                        self.consts,
                        self.findings,
                    );
                }
                if let Some((_, subpat)) = &pat_ident.subpat {
                    self.visit_pat(subpat);
                }
            }
            syn::Pat::Path(pat_path) => {
                if matches!(context(&self.stack), Context::Color { .. }) {
                    self.check_const_path(pat_path, true);
                    self.visit_path_const_args(&pat_path.path);
                }
            }
            syn::Pat::Lit(lit) => {
                if matches!(context(&self.stack), Context::Color { .. }) {
                    self.check_lit(&lit.lit, true);
                }
            }
            syn::Pat::Range(range) => {
                if matches!(context(&self.stack), Context::Color { .. }) {
                    if let Some(start) = &range.start {
                        self.visit_expr_in_position(start, true);
                    }
                    if let Some(end) = &range.end {
                        self.visit_expr_in_position(end, true);
                    }
                }
            }
            syn::Pat::Macro(pat_macro) => {
                if let Ok(parsed) =
                    syn::Pat::parse_multi_with_leading_vert.parse2(pat_macro.mac.tokens.clone())
                {
                    self.visit_pat(&parsed);
                }
            }
            _ => visit::visit_pat(self, pat),
        }
    }
}

fn classify_syn_call(call: &syn::ExprCall) -> Option<Frame> {
    let syn::Expr::Path(expr_path) = call.func.as_ref() else {
        return None;
    };
    if expr_path.qself.is_some() {
        return None;
    }
    let segs: Vec<String> = expr_path
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    let last = segs.last()?.as_str();
    let prefix = &segs[..segs.len() - 1];
    let open_span = call.paren_token.span.open();
    let open = open_span.byte_range().start;
    let open_line = open_span.start().line;
    if let Some(color_call) = COLOR_CALLS.iter().find(|c| **c == last) {
        return Some(Frame::Color {
            call: color_call,
            open,
            open_line,
        });
    }
    if last == CONVERSION_CALL && prefix.last().map(String::as_str) == Some(CONVERSION_TYPE) {
        return Some(Frame::Design {
            call: CONVERSION_LABEL,
            method: false,
            open,
            open_line,
        });
    }
    if !prefix.is_empty() && !prefix.iter().any(|s| s == GPUI_PATH_SEGMENT) {
        return None;
    }
    if last == RATIO_CALL {
        return Some(Frame::Ratio);
    }
    DESIGN_ARG_CALLS
        .iter()
        .find(|c| **c == last)
        .map(|design_call| Frame::Design {
            call: design_call,
            method: false,
            open,
            open_line,
        })
}

fn classify_syn_method_call(call: &syn::ExprMethodCall, name: &str) -> Option<Frame> {
    if name == RATIO_CALL {
        return Some(Frame::Ratio);
    }
    let open_span = call.paren_token.span.open();
    let open = open_span.byte_range().start;
    let open_line = open_span.start().line;
    DESIGN_ARG_CALLS
        .iter()
        .find(|c| **c == name)
        .map(|design_call| Frame::Design {
            call: design_call,
            method: true,
            open,
            open_line,
        })
}

fn local_const_ref(expr_path: &syn::ExprPath) -> Option<(String, Span)> {
    if expr_path.qself.is_some() || expr_path.path.leading_colon.is_some() {
        return None;
    }
    let segs = &expr_path.path.segments;
    match segs.len() {
        1 => {
            let ident = &segs[0].ident;
            Some((ident.to_string(), ident.span()))
        }
        2 if LOCAL_PATH_SEGMENTS.contains(&segs[0].ident.to_string().as_str()) => {
            let ident = &segs[1].ident;
            Some((ident.to_string(), ident.span()))
        }
        _ => None,
    }
}

fn numeric_lit_text(lit: &syn::Lit) -> Option<String> {
    match lit {
        syn::Lit::Int(i) => Some(i.to_string()),
        syn::Lit::Float(f) => Some(f.to_string()),
        _ => None,
    }
}

fn is_direct_numeric_lit(expr: &syn::Expr) -> bool {
    matches!(expr, syn::Expr::Lit(lit) if numeric_lit_text(&lit.lit).is_some())
}

fn is_comparison_op(op: &syn::BinOp) -> bool {
    matches!(
        op,
        syn::BinOp::Eq(_)
            | syn::BinOp::Ne(_)
            | syn::BinOp::Lt(_)
            | syn::BinOp::Le(_)
            | syn::BinOp::Gt(_)
            | syn::BinOp::Ge(_)
    )
}

fn is_matches_macro_path(path: &syn::Path) -> bool {
    path.segments
        .last()
        .is_some_and(|seg| seg.ident == MATCHES_IDENT)
}

fn is_macro_rules(mac: &syn::Macro) -> bool {
    mac.path.is_ident(MACRO_RULES_IDENT)
}

fn is_repeat_macro(mac: &syn::Macro) -> bool {
    matches!(mac.delimiter, syn::MacroDelimiter::Bracket(_))
        && mac
            .path
            .segments
            .last()
            .is_some_and(|seg| REPEAT_MACROS.contains(&seg.ident.to_string().as_str()))
}

fn is_uppercase_ident(ident: &syn::Ident) -> bool {
    let text = ident.to_string();
    let bare = text.strip_prefix("r#").unwrap_or(&text);
    bare.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
}

fn is_uppercase_path_expr(expr: &syn::Expr) -> bool {
    let syn::Expr::Path(expr_path) = expr else {
        return false;
    };
    expr_path
        .path
        .segments
        .last()
        .is_some_and(|seg| is_uppercase_ident(&seg.ident))
}

fn macro_inner_byte_range(mac: &syn::Macro) -> Option<Range<usize>> {
    let delim = match &mac.delimiter {
        syn::MacroDelimiter::Paren(p) => p.span,
        syn::MacroDelimiter::Brace(b) => b.span,
        syn::MacroDelimiter::Bracket(b) => b.span,
    };
    let start = delim.open().byte_range().end;
    let end = delim.close().byte_range().start;
    (start < end).then_some(start..end)
}

fn has_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("cfg") {
            return false;
        }
        match attr.parse_args::<syn::Meta>() {
            Ok(meta) => cfg_meta_requires_test(&meta).unwrap_or(false),
            Err(_) => false,
        }
    })
}

fn cfg_meta_requires_test(meta: &syn::Meta) -> syn::Result<bool> {
    match meta {
        syn::Meta::Path(path) => Ok(path.is_ident("test")),
        syn::Meta::NameValue(_) => Ok(false),
        syn::Meta::List(list) => {
            let items =
                list.parse_args_with(Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)?;
            let mut sub_results = Vec::with_capacity(items.len());
            for item in &items {
                sub_results.push(cfg_meta_requires_test(item)?);
            }
            if list.path.is_ident("all") {
                Ok(sub_results.into_iter().any(|requires| requires))
            } else if list.path.is_ident("any") {
                Ok(!sub_results.is_empty() && sub_results.into_iter().all(|requires| requires))
            } else {
                Ok(false)
            }
        }
    }
}

fn expr_attrs(expr: &syn::Expr) -> &[syn::Attribute] {
    match expr {
        syn::Expr::Array(e) => &e.attrs,
        syn::Expr::Assign(e) => &e.attrs,
        syn::Expr::Async(e) => &e.attrs,
        syn::Expr::Await(e) => &e.attrs,
        syn::Expr::Binary(e) => &e.attrs,
        syn::Expr::Block(e) => &e.attrs,
        syn::Expr::Break(e) => &e.attrs,
        syn::Expr::Call(e) => &e.attrs,
        syn::Expr::Cast(e) => &e.attrs,
        syn::Expr::Closure(e) => &e.attrs,
        syn::Expr::Const(e) => &e.attrs,
        syn::Expr::Continue(e) => &e.attrs,
        syn::Expr::Field(e) => &e.attrs,
        syn::Expr::ForLoop(e) => &e.attrs,
        syn::Expr::Group(e) => &e.attrs,
        syn::Expr::If(e) => &e.attrs,
        syn::Expr::Index(e) => &e.attrs,
        syn::Expr::Infer(e) => &e.attrs,
        syn::Expr::Let(e) => &e.attrs,
        syn::Expr::Lit(e) => &e.attrs,
        syn::Expr::Loop(e) => &e.attrs,
        syn::Expr::Macro(e) => &e.attrs,
        syn::Expr::Match(e) => &e.attrs,
        syn::Expr::MethodCall(e) => &e.attrs,
        syn::Expr::Paren(e) => &e.attrs,
        syn::Expr::Path(e) => &e.attrs,
        syn::Expr::Range(e) => &e.attrs,
        syn::Expr::RawAddr(e) => &e.attrs,
        syn::Expr::Reference(e) => &e.attrs,
        syn::Expr::Repeat(e) => &e.attrs,
        syn::Expr::Return(e) => &e.attrs,
        syn::Expr::Struct(e) => &e.attrs,
        syn::Expr::Try(e) => &e.attrs,
        syn::Expr::TryBlock(e) => &e.attrs,
        syn::Expr::Tuple(e) => &e.attrs,
        syn::Expr::Unary(e) => &e.attrs,
        syn::Expr::Unsafe(e) => &e.attrs,
        syn::Expr::While(e) => &e.attrs,
        syn::Expr::Yield(e) => &e.attrs,
        _ => &[],
    }
}

fn context(stack: &[Frame]) -> Context {
    for frame in stack.iter().rev() {
        match *frame {
            Frame::Design {
                call,
                method,
                open,
                open_line,
            } => {
                return Context::Design {
                    call,
                    method,
                    open,
                    open_line,
                };
            }
            Frame::Color {
                call,
                open,
                open_line,
            } => {
                return Context::Color {
                    call,
                    open,
                    open_line,
                };
            }
            Frame::Ratio | Frame::Index => return Context::Allowed,
            Frame::Array | Frame::Block | Frame::Other => {}
        }
    }
    Context::Free
}

fn classify_call(lexed: &LexedFile, code: &str, open: usize) -> Frame {
    let bytes = code.as_bytes();
    let end = code[..open].trim_end().len();
    if end == 0 || !is_ident_byte(bytes[end - 1]) {
        return Frame::Other;
    }
    let start = ident_start_before(bytes, end);
    if !is_word_start(bytes, start) || is_preceded_by_keyword(code, start, "fn") {
        return Frame::Other;
    }
    let name = &code[start..end];
    let segments = path_segments_before(code, start);
    let method = start > 0 && bytes[start - 1] == b'.';
    let open_line = lexed.line_of_offset(open);
    if !method && let Some(call) = COLOR_CALLS.iter().find(|call| **call == name) {
        return Frame::Color {
            call,
            open,
            open_line,
        };
    }
    if name == CONVERSION_CALL && segments.first() == Some(&CONVERSION_TYPE) {
        return Frame::Design {
            call: CONVERSION_LABEL,
            method: false,
            open,
            open_line,
        };
    }
    if !segments.is_empty() && !segments.contains(&GPUI_PATH_SEGMENT) {
        return Frame::Other;
    }
    if name == RATIO_CALL {
        return Frame::Ratio;
    }
    if let Some(call) = DESIGN_ARG_CALLS.iter().find(|call| **call == name) {
        return Frame::Design {
            call,
            method,
            open,
            open_line,
        };
    }
    Frame::Other
}

fn classify_bracket(code: &str, open: usize) -> Frame {
    let bytes = code.as_bytes();
    let Some(p) = prev_non_whitespace(bytes, open) else {
        return Frame::Array;
    };
    if matches!(bytes[p], b')' | b']') {
        return Frame::Index;
    }
    if !is_ident_byte(bytes[p]) {
        return Frame::Array;
    }
    let word_start = ident_start_before(bytes, p + 1);
    let word = &code[word_start..=p];
    let is_label = word_start > 0 && bytes[word_start - 1] == b'\'';
    if is_label || ARRAY_EXPRESSION_KEYWORDS.contains(&word) {
        Frame::Array
    } else {
        Frame::Index
    }
}

fn is_struct_pattern(code: &str, name: usize, brace: usize) -> bool {
    let bytes = code.as_bytes();
    let Some(close) = matching_brace(bytes, brace) else {
        return false;
    };
    let mut unit_start = path_start(code, name);
    let mut pos = skip_whitespace(bytes, close + 1);
    loop {
        if let Some(terminator) = pattern_terminator(&bytes[pos..]) {
            return is_pattern_start(code, unit_start, terminator);
        }
        let Some(open) = enclosing_opener(code, unit_start) else {
            return false;
        };
        let next = bytes.get(pos).copied();
        if bytes[open] == b'|' {
            return next == Some(b',');
        }
        if is_matches_macro(code, open) {
            return find_at_depth_zero(bytes, open + 1, b',', b"").is_some_and(|comma| {
                comma < unit_start && !contains_word(&code[comma..unit_start], "if")
            });
        }
        let Some((group_start, closer)) = pattern_group(code, open) else {
            return false;
        };
        if next != Some(b',') && next != Some(closer) {
            return false;
        }
        let Some(group_close) = find_at_depth_zero(bytes, open + 1, closer, b"") else {
            return false;
        };
        unit_start = group_start;
        pos = skip_whitespace(bytes, group_close + 1);
    }
}

fn pattern_terminator(next: &[u8]) -> Option<Terminator> {
    if next.starts_with(b"=>") {
        Some(Terminator::Arrow)
    } else if next.starts_with(b"=") && !next.starts_with(b"==") {
        Some(Terminator::Assign)
    } else if next.starts_with(b":") {
        Some(Terminator::Colon)
    } else if next.starts_with(b"|") && !next.starts_with(b"||") {
        Some(Terminator::Bar)
    } else if starts_with_word(next, b"if") {
        Some(Terminator::Guard)
    } else if starts_with_word(next, b"in") {
        Some(Terminator::In)
    } else {
        None
    }
}

struct PatternPrefix {
    prev: Option<u8>,
    single_bar: bool,
    after_let: bool,
    after_for: bool,
}

fn pattern_prefix(code: &str, start: usize) -> PatternPrefix {
    let mut head = start;
    loop {
        let before = code[..head].trim_end();
        if let Some(rest) = before.strip_suffix('&') {
            head = rest.len();
        } else if let Some(rest) = before.strip_suffix('@') {
            head = ident_start_before(code.as_bytes(), rest.trim_end().len());
        } else if let Some(keyword) = ["mut", "ref"]
            .into_iter()
            .find(|keyword| is_preceded_by_keyword(code, head, keyword))
        {
            head = before.len() - keyword.len();
        } else if before.ends_with(']')
            && let Some(open) = enclosing_opener(code, before.len() - 1)
            && code[..open].ends_with('#')
        {
            head = open - 1;
        } else {
            break;
        }
    }
    let before = code[..head].trim_end();
    let prev = before.bytes().last();
    PatternPrefix {
        prev,
        single_bar: prev == Some(b'|') && !before.ends_with("||"),
        after_let: is_preceded_by_keyword(code, head, "let"),
        after_for: is_preceded_by_keyword(code, head, "for"),
    }
}

fn is_pattern_start(code: &str, unit_start: usize, terminator: Terminator) -> bool {
    let p = pattern_prefix(code, unit_start);
    match terminator {
        Terminator::Assign => {
            p.after_let || matches!(p.prev, Some(b';' | b'{' | b'}')) || p.single_bar
        }
        Terminator::Colon => matches!(p.prev, Some(b'(' | b',')) || p.single_bar || p.after_let,
        Terminator::Arrow | Terminator::Guard => {
            matches!(p.prev, Some(b'{' | b',' | b'}')) || p.single_bar
        }
        Terminator::Bar => {
            matches!(p.prev, Some(b'{' | b',' | b'}' | b'(' | b'['))
                || p.single_bar
                || p.after_let
                || p.after_for
        }
        Terminator::In => p.after_for,
    }
}

fn pattern_group(code: &str, open: usize) -> Option<(usize, u8)> {
    let bytes = code.as_bytes();
    match bytes[open] {
        b'(' => {
            let end = code[..open].trim_end().len();
            if end == 0 || !is_ident_byte(bytes[end - 1]) {
                return Some((open, b')'));
            }
            let start = ident_start_before(bytes, end);
            if ARRAY_EXPRESSION_KEYWORDS.contains(&&code[start..end]) {
                Some((open, b')'))
            } else if bytes[start].is_ascii_uppercase() {
                Some((path_start(code, start), b')'))
            } else {
                None
            }
        }
        b'[' => matches!(classify_bracket(code, open), Frame::Array).then_some((open, b']')),
        _ => struct_pattern_start(code, open).map(|start| (start, b'}')),
    }
}

fn struct_pattern_start(code: &str, open: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let end = code[..open].trim_end().len();
    let start = ident_start_before(bytes, end);
    if start == end || !bytes[start].is_ascii_uppercase() {
        return None;
    }
    let head = path_start(code, start);
    let p = pattern_prefix(code, head);
    let opens_pattern = matches!(p.prev, Some(b'(' | b',' | b'{' | b'}' | b':' | b'[' | b';'))
        || p.single_bar
        || p.after_let
        || p.after_for;
    opens_pattern.then_some(head)
}

fn path_start(code: &str, start: usize) -> usize {
    let mut head = start;
    while code[..head].ends_with("::") {
        head = ident_start_before(code.as_bytes(), head - 2);
    }
    head
}

fn enclosing_opener(code: &str, before: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut seen_bar = false;
    for pos in (0..before).rev() {
        match bytes[pos] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    return Some(pos);
                }
                depth -= 1;
            }
            b'|' if depth == 0 && !seen_bar => {
                if is_closure_opener(code, pos) {
                    return Some(pos);
                }
                seen_bar = true;
            }
            _ => {}
        }
    }
    None
}

fn is_closure_opener(code: &str, bar: usize) -> bool {
    let bytes = code.as_bytes();
    let opens = prev_non_whitespace(bytes, bar).is_none_or(|p| {
        matches!(bytes[p], b'(' | b',' | b'=' | b'{' | b';' | b'[' | b':')
            || bytes[..=p].ends_with(b"=>")
    }) || ["move", "return"]
        .into_iter()
        .any(|keyword| is_preceded_by_keyword(code, bar, keyword));
    opens && find_at_depth_zero(bytes, bar + 1, b'|', b"=").is_some()
}

fn is_matches_macro(code: &str, open: usize) -> bool {
    code.as_bytes()[open] == b'(' && is_preceded_by_keyword(code, open, MATCHES_MACRO)
}

fn starts_with_word(next: &[u8], word: &[u8]) -> bool {
    next.starts_with(word) && next.get(word.len()).is_none_or(|&b| !is_ident_byte(b))
}

fn contains_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .any(|i| is_word_start(bytes, i) && starts_with_word(&bytes[i..], word.as_bytes()))
}

fn is_array_length(bytes: &[u8], start: usize, stack: &[Frame]) -> bool {
    matches!(stack.last(), Some(Frame::Array))
        && prev_non_whitespace(bytes, start).is_some_and(|p| bytes[p] == b';')
}

fn is_non_value_operand(bytes: &[u8], start: usize, end: usize) -> bool {
    let next = &bytes[skip_whitespace(bytes, end).min(bytes.len())..];
    let next_is_shift = next.starts_with(b"<<") || next.starts_with(b">>");
    if !next_is_shift
        && [&b"=>"[..], b"..", b"==", b"!=", b"<", b">"]
            .iter()
            .any(|op| next.starts_with(op))
    {
        return true;
    }
    let Some(p) = prev_non_whitespace(bytes, start) else {
        return false;
    };
    let before = |back: usize| p.checked_sub(back).map(|q| bytes[q]);
    match bytes[p] {
        b'<' => before(1) != Some(b'<'),
        b'>' => !matches!(before(1), Some(b'=' | b'-' | b'>')),
        b'=' => match before(1) {
            Some(b'<') => before(2) != Some(b'<'),
            Some(b'>') => before(2) != Some(b'>'),
            Some(b'=' | b'!' | b'.') => true,
            _ => false,
        },
        b'.' => before(1) == Some(b'.'),
        _ => false,
    }
}

fn is_sole_argument(bytes: &[u8], open: usize, start: usize, end: usize) -> bool {
    prev_non_whitespace(bytes, start) == Some(open)
        && bytes.get(skip_whitespace(bytes, end)) == Some(&b')')
}

fn is_local_reference(code: &str, start: usize) -> bool {
    let before = &code[..start];
    if before.ends_with("::") {
        let segments = path_segments_before(code, start);
        return segments.len() == 1 && LOCAL_PATH_SEGMENTS.contains(&segments[0]);
    }
    if before.ends_with('.') {
        return before.ends_with("..");
    }
    true
}

fn is_type_position(code: &str, start: usize) -> bool {
    let bytes = code.as_bytes();
    let mut head_end = start;
    while code[..head_end].ends_with("::") {
        head_end = ident_start_before(bytes, head_end - 2);
    }
    let head = code[..head_end].trim_end();
    if head.ends_with("->") {
        return true;
    }
    TYPE_POSITION_KEYWORDS
        .iter()
        .any(|kw| is_preceded_by_keyword(code, head.len(), kw))
}

fn path_segments_before(code: &str, start: usize) -> Vec<&str> {
    let bytes = code.as_bytes();
    let mut segments = Vec::new();
    let mut end = start;
    while code[..end].ends_with("::") {
        let seg_end = end - 2;
        let seg_start = ident_start_before(bytes, seg_end);
        if seg_start == seg_end {
            break;
        }
        segments.push(&code[seg_start..seg_end]);
        end = seg_start;
    }
    segments
}

fn is_preceded_by_keyword(code: &str, start: usize, keyword: &str) -> bool {
    code[..start]
        .trim_end()
        .strip_suffix(keyword)
        .is_some_and(|rest| rest.bytes().last().is_none_or(|b| !is_ident_byte(b)))
}

fn is_item_keyword(bytes: &[u8], start: usize) -> bool {
    let is_lifetime = start > 0 && bytes[start - 1] == b'\'';
    let in_generic_params =
        prev_non_whitespace(bytes, start).is_some_and(|p| matches!(bytes[p], b'<' | b','));
    !is_lifetime && !in_generic_params
}

fn const_name_and_initializer(code: &str, after_keyword: usize) -> Option<(&str, Range<usize>)> {
    let bytes = code.as_bytes();
    let mut pos = skip_whitespace(bytes, after_keyword);
    let mut name_end = ident_end(bytes, pos);
    if name_end == pos {
        return None;
    }
    let mut name = &code[pos..name_end];
    if name == "fn" {
        return None;
    }
    if name == "mut" {
        pos = skip_whitespace(bytes, name_end);
        name_end = ident_end(bytes, pos);
        if name_end == pos {
            return None;
        }
        name = &code[pos..name_end];
    }
    let colon = skip_whitespace(bytes, name_end);
    if bytes.get(colon) != Some(&b':') || bytes.get(colon + 1) == Some(&b':') {
        return None;
    }
    let eq = find_at_depth_zero(bytes, colon + 1, b'=', b";{}")?;
    let semi = find_at_depth_zero(bytes, eq + 1, b';', b"}")?;
    Some((name, eq + 1..semi))
}

fn find_at_depth_zero(bytes: &[u8], from: usize, target: u8, stops: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, &b) in bytes.iter().enumerate().skip(from) {
        if depth == 0 && b == target {
            return Some(offset);
        }
        if depth == 0 && stops.contains(&b) {
            return None;
        }
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

fn module_body_range(code: &str, module: &str) -> Option<ByteRange> {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
            i += 1;
            continue;
        }
        let end = ident_end(bytes, i);
        if &code[i..end] == "mod" {
            let name_start = skip_whitespace(bytes, end);
            let name_end = ident_end(bytes, name_start);
            let brace = skip_whitespace(bytes, name_end);
            if &code[name_start..name_end] == module && bytes.get(brace) == Some(&b'{') {
                let close = matching_brace(bytes, brace)?;
                return Some(ByteRange {
                    start: brace,
                    end: close + 1,
                });
            }
        }
        i = end;
    }
    None
}

fn matching_brace(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_value_helper(name: &str) -> bool {
    if TEXT_SIZE_HELPERS.contains(&name) {
        return true;
    }
    let suffixes_after = |prefixes: &[&str]| -> Vec<&str> {
        prefixes
            .iter()
            .filter_map(|prefix| name.strip_prefix(prefix)?.strip_prefix('_'))
            .collect()
    };
    if suffixes_after(&CORNER_PREFIXES)
        .iter()
        .any(|s| CORNER_VALUE_SUFFIXES.contains(s))
    {
        return true;
    }
    if suffixes_after(&BORDER_PREFIXES)
        .iter()
        .any(|s| is_border_width_value(s))
    {
        return true;
    }
    suffixes_after(&BOX_PREFIXES).iter().any(|s| {
        let length = s.strip_prefix("neg_").unwrap_or(s);
        is_box_length_value(length)
    })
}

fn is_box_length_value(suffix: &str) -> bool {
    if suffix == "px" {
        return true;
    }
    let whole = suffix.strip_suffix("p5").unwrap_or(suffix);
    !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && (suffix != whole || whole.bytes().any(|b| b != b'0'))
}

fn is_border_width_value(suffix: &str) -> bool {
    !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && suffix.parse::<u32>().is_ok_and(|width| width >= 2)
}

fn numeric_literal_end(bytes: &[u8], start: usize) -> usize {
    let is_radix =
        bytes[start] == b'0' && matches!(bytes.get(start + 1), Some(b'x' | b'X' | b'o' | b'b'));
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if is_ident_byte(b) {
            i += 1;
            continue;
        }
        if b == b'.' {
            let next = bytes.get(i + 1).copied();
            let continues_number = next.is_some_and(|n| n.is_ascii_digit());
            let bare_trailing_dot = !next.is_some_and(|n| n == b'.' || is_ident_start(n));
            if continues_number || bare_trailing_dot {
                i += 1;
                continue;
            }
        }
        let is_exponent_sign = matches!(b, b'+' | b'-')
            && !is_radix
            && i >= start + 2
            && matches!(bytes[i - 1], b'e' | b'E')
            && bytes[i - 2].is_ascii_digit()
            && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
        if is_exponent_sign {
            i += 1;
            continue;
        }
        break;
    }
    i
}

fn is_tuple_field(bytes: &[u8], start: usize) -> bool {
    start >= 2
        && bytes[start - 1] == b'.'
        && (is_ident_byte(bytes[start - 2]) || matches!(bytes[start - 2], b')' | b']'))
}

fn is_small_integer(literal: &str) -> bool {
    let compact: String = literal.chars().filter(|c| *c != '_').collect();
    let unsigned = compact.strip_prefix('-').unwrap_or(&compact);
    let digits = NUMERIC_SUFFIXES
        .iter()
        .filter(|suffix| !suffix.starts_with('f'))
        .find_map(|suffix| unsigned.strip_suffix(suffix))
        .unwrap_or(unsigned);
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits
            .parse::<u32>()
            .is_ok_and(|value| value <= SMALL_INTEGER_MAX)
}

fn is_zero_literal(literal: &str) -> bool {
    let compact: String = literal.chars().filter(|c| *c != '_').collect();
    let lower = compact.to_ascii_lowercase();
    let unsigned = lower.strip_prefix('-').unwrap_or(&lower);
    if let Some(digits) = ["0x", "0o", "0b"]
        .iter()
        .find_map(|prefix| unsigned.strip_prefix(prefix))
    {
        let digits = NUMERIC_SUFFIXES
            .iter()
            .find_map(|suffix| digits.strip_suffix(suffix))
            .unwrap_or(digits);
        return !digits.is_empty() && digits.bytes().all(|b| b == b'0');
    }
    let unsuffixed = NUMERIC_SUFFIXES
        .iter()
        .find_map(|suffix| unsigned.strip_suffix(suffix))
        .unwrap_or(unsigned);
    let mantissa = unsuffixed.split('e').next().unwrap_or(unsuffixed);
    !mantissa.is_empty() && mantissa.bytes().all(|b| b == b'0' || b == b'.')
}

fn prev_non_whitespace(bytes: &[u8], before: usize) -> Option<usize> {
    bytes[..before]
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
}

fn skip_whitespace(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn ident_start_before(bytes: &[u8], end: usize) -> usize {
    let mut start = end;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    start
}

fn ident_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    end
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
