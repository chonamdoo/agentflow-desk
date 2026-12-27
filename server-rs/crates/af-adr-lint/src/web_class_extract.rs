use std::collections::BTreeSet;

use crate::lexer::{Language, LexedFile, StringLiteral};
use crate::text::{is_word_end, is_word_start};

const CLASS_HELPERS: [&str; 5] = ["cn", "clsx", "classNames", "twMerge", "twJoin"];
const MAX_BINDING_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumedClassFragment {
    pub text: String,
    pub literal_line: usize,
    pub consumer_line: usize,
    pub binding_name: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExprMode {
    ClassValue,
    HelperArg,
}

struct StaticBinding {
    name: String,
    def_offset: usize,
    scope_start: usize,
    scope_end: usize,
    require_prior_decl: bool,
    rhs_range: Option<(usize, usize)>,
}

struct StaticBindingTable {
    bindings: Vec<StaticBinding>,
}

impl StaticBindingTable {
    fn from_lexed(lexed: &LexedFile) -> Self {
        let mut table = Self {
            bindings: Vec::new(),
        };
        let code = &lexed.code_no_strings;
        let code_only = &lexed.code_only;
        let scopes = collect_brace_scopes(code);
        collect_ts_fn_param_bindings(code, code_only, &scopes, &mut table);
        collect_ts_var_bindings(code, code_only, &scopes, &mut table);
        table
    }

    fn insert(&mut self, binding: StaticBinding) {
        self.bindings.push(binding);
    }

    fn resolve(&self, name: &str, ref_offset: usize) -> Option<(usize, usize)> {
        let mut best: Option<&StaticBinding> = None;
        for b in &self.bindings {
            if b.name != name || ref_offset < b.scope_start || ref_offset >= b.scope_end {
                continue;
            }
            if b.require_prior_decl && b.def_offset > ref_offset {
                continue;
            }
            best = match best {
                None => Some(b),
                Some(cur) => {
                    let b_len = b.scope_end - b.scope_start;
                    let cur_len = cur.scope_end - cur.scope_start;
                    if b_len < cur_len {
                        Some(b)
                    } else if b_len > cur_len {
                        Some(cur)
                    } else {
                        let b_prior = b.def_offset <= ref_offset;
                        let cur_prior = cur.def_offset <= ref_offset;
                        match (b_prior, cur_prior) {
                            (true, false) => Some(b),
                            (false, true) => Some(cur),
                            _ if b.def_offset >= cur.def_offset => Some(b),
                            _ => Some(cur),
                        }
                    }
                }
            };
        }
        best?.rhs_range
    }
}

#[derive(Clone, Copy)]
struct EvalCtx<'b> {
    consumer_line: usize,
    binding_name: Option<&'b str>,
    depth: usize,
}

impl<'b> EvalCtx<'b> {
    fn root(consumer_line: usize) -> Self {
        Self {
            consumer_line,
            binding_name: None,
            depth: 0,
        }
    }

    fn deeper(self) -> Self {
        Self {
            consumer_line: self.consumer_line,
            binding_name: self.binding_name,
            depth: self.depth + 1,
        }
    }

    fn with_binding<'c>(self, name: &'c str) -> EvalCtx<'c> {
        EvalCtx {
            consumer_line: self.consumer_line,
            binding_name: Some(name),
            depth: self.depth + 1,
        }
    }
}

struct Extractor<'a> {
    lexed: &'a LexedFile,
    bindings: StaticBindingTable,
    out: Vec<ConsumedClassFragment>,
    seen: BTreeSet<(usize, usize, String)>,
    visited_expr_spans: Vec<(usize, usize)>,
    visited_bindings: Vec<(usize, usize)>,
}

pub fn extract_consumed_web_class_fragments(lexed: &LexedFile) -> Vec<ConsumedClassFragment> {
    if !matches!(lexed.language, Language::TsJs { .. }) {
        return Vec::new();
    }
    let bindings = StaticBindingTable::from_lexed(lexed);
    let mut ext = Extractor {
        lexed,
        bindings,
        out: Vec::new(),
        seen: BTreeSet::new(),
        visited_expr_spans: Vec::new(),
        visited_bindings: Vec::new(),
    };
    ext.scan_jsx_and_dom_class_sites();
    ext.scan_class_list_calls();
    ext.scan_standalone_helper_calls();
    ext.out
}

impl<'a> Extractor<'a> {
    fn emit_literal(
        &mut self,
        lit: &StringLiteral,
        consumer_line: usize,
        binding_name: Option<&str>,
    ) {
        for (line_no, raw_line) in (lit.start_line..).zip(lit.value.split('\n')) {
            if !raw_line.trim().is_empty()
                && self
                    .seen
                    .insert((line_no, consumer_line, raw_line.to_string()))
            {
                self.out.push(ConsumedClassFragment {
                    text: raw_line.to_string(),
                    literal_line: line_no,
                    consumer_line,
                    binding_name: binding_name.map(ToString::to_string),
                });
            }
        }
    }

    fn find_string_at(&self, start_byte: usize) -> Option<&'a StringLiteral> {
        let idx = self
            .lexed
            .strings
            .binary_search_by_key(&start_byte, |s| s.start_byte)
            .ok()?;
        self.lexed.strings.get(idx)
    }

    fn is_covered_by_visited(&self, pos: usize) -> bool {
        self.visited_expr_spans
            .iter()
            .any(|&(s, e)| pos >= s && pos < e)
    }

    fn scan_jsx_and_dom_class_sites(&mut self) {
        let code = &self.lexed.code_no_strings;
        let code_only = &self.lexed.code_only;
        let bytes = code.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if is_ident_start(bytes[i]) && is_word_start(bytes, i) {
                let start = i;
                while i < bytes.len() && is_ident_cont(bytes[i]) {
                    i += 1;
                }
                let ident = &code[start..i];
                if !is_class_prop_name(ident) {
                    continue;
                }
                let mut before = start;
                while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                    before -= 1;
                }
                let preceded_by_dot = before > 0 && bytes[before - 1] == b'.';
                let mut after = i;
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }

                if preceded_by_dot && ident == "className" {
                    let assign_start = if bytes.get(after) == Some(&b'=')
                        && bytes.get(after + 1) != Some(&b'=')
                        && bytes.get(after + 1) != Some(&b'>')
                    {
                        Some(after + 1)
                    } else if bytes.get(after) == Some(&b'+') && bytes.get(after + 1) == Some(&b'=')
                    {
                        Some(after + 2)
                    } else {
                        None
                    };
                    if let Some(rhs_raw_start) = assign_start {
                        let rhs_end = find_ts_stmt_end(code, code_only, rhs_raw_start);
                        let consumer_line = self.lexed.line_of_offset(start);
                        self.visited_expr_spans.push((rhs_raw_start, rhs_end));
                        self.eval_expr(
                            rhs_raw_start,
                            rhs_end,
                            ExprMode::ClassValue,
                            EvalCtx::root(consumer_line),
                        );
                    }
                    continue;
                }

                if !preceded_by_dot
                    && !is_js_var_decl_prefix(code, before)
                    && bytes.get(after) == Some(&b'=')
                    && bytes.get(after + 1) != Some(&b'=')
                    && bytes.get(after + 1) != Some(&b'>')
                    && is_inside_jsx_opening_tag(code, code_only, start)
                {
                    let mut val_start = after + 1;
                    while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
                        val_start += 1;
                    }
                    let consumer_line = self.lexed.line_of_offset(start);
                    if val_start < bytes.len() {
                        let first_only = code_only.as_bytes()[val_start];
                        if matches!(first_only, b'"' | b'\'') {
                            if let Some(lit) = self.find_string_at(val_start) {
                                self.visited_expr_spans.push((lit.start_byte, lit.end_byte));
                                self.emit_literal(lit, consumer_line, None);
                            }
                        } else if bytes[val_start] == b'{'
                            && let Some(close) = find_matching_delim(code, val_start, b'{', b'}')
                        {
                            self.visited_expr_spans.push((val_start + 1, close));
                            self.eval_expr(
                                val_start + 1,
                                close,
                                ExprMode::ClassValue,
                                EvalCtx::root(consumer_line),
                            );
                        }
                    }
                    continue;
                }

                if !preceded_by_dot
                    && ident != "class"
                    && bytes.get(after) == Some(&b':')
                    && bytes.get(after + 1) != Some(&b':')
                    && is_object_literal_prop_position(code, start)
                {
                    let rhs_start = after + 1;
                    let rhs_end = find_object_prop_value_end(code, rhs_start);
                    let consumer_line = self.lexed.line_of_offset(start);
                    self.visited_expr_spans.push((rhs_start, rhs_end));
                    self.eval_expr(
                        rhs_start,
                        rhs_end,
                        ExprMode::ClassValue,
                        EvalCtx::root(consumer_line),
                    );
                }
            } else {
                i += 1;
            }
        }
    }

    fn scan_class_list_calls(&mut self) {
        let code = &self.lexed.code_no_strings;
        let bytes = code.as_bytes();
        let needle = b".classList.";
        let mut i = 0usize;
        while i + needle.len() < bytes.len() {
            if &bytes[i..i + needle.len()] == needle {
                let m_start = i + needle.len();
                let mut m_end = m_start;
                while m_end < bytes.len() && is_ident_cont(bytes[m_end]) {
                    m_end += 1;
                }
                let method = &code[m_start..m_end];
                if matches!(method, "add" | "remove" | "toggle" | "replace") {
                    let mut after = m_end;
                    while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        after += 1;
                    }
                    if after < bytes.len()
                        && bytes[after] == b'('
                        && let Some(close) = find_matching_delim(code, after, b'(', b')')
                    {
                        let consumer_line = self.lexed.line_of_offset(i);
                        self.visited_expr_spans.push((after + 1, close));
                        let args = split_top_level_spans(code, after + 1, close, b',');
                        let take_count = if method == "toggle" { 1 } else { args.len() };
                        for (arg_s, arg_e) in args.into_iter().take(take_count) {
                            self.eval_expr(
                                arg_s,
                                arg_e,
                                ExprMode::ClassValue,
                                EvalCtx::root(consumer_line),
                            );
                        }
                        i = close + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }

    fn scan_standalone_helper_calls(&mut self) {
        let code = &self.lexed.code_no_strings;
        for helper in CLASS_HELPERS {
            for (call_pos, open_paren, close_paren) in find_call_spans(code, helper) {
                if self.is_covered_by_visited(call_pos) {
                    continue;
                }
                let consumer_line = self.lexed.line_of_offset(call_pos);
                self.eval_helper_args(open_paren + 1, close_paren, EvalCtx::root(consumer_line));
            }
        }
        for (call_pos, open_paren, close_paren) in find_call_spans(code, "cva") {
            if self.is_covered_by_visited(call_pos) {
                continue;
            }
            let consumer_line = self.lexed.line_of_offset(call_pos);
            self.eval_cva_args(open_paren + 1, close_paren, EvalCtx::root(consumer_line));
        }
    }

    fn eval_helper_args(&mut self, args_start: usize, args_end: usize, ctx: EvalCtx<'_>) {
        let code = &self.lexed.code_no_strings;
        for (arg_s, arg_e) in split_top_level_spans(code, args_start, args_end, b',') {
            self.eval_expr(arg_s, arg_e, ExprMode::HelperArg, ctx.deeper());
        }
    }

    fn eval_cva_args(&mut self, args_start: usize, args_end: usize, ctx: EvalCtx<'_>) {
        let code = &self.lexed.code_no_strings;
        let args = split_top_level_spans(code, args_start, args_end, b',');
        if let Some(&(base_s, base_e)) = args.first() {
            self.eval_expr(base_s, base_e, ExprMode::ClassValue, ctx.deeper());
        }
        if let Some(&(cfg_s, cfg_e)) = args.get(1) {
            let (s, e) = trim_span(self.lexed.code_only.as_bytes(), cfg_s, cfg_e);
            if s + 1 < e
                && code.as_bytes()[s] == b'{'
                && find_matching_delim(code, s, b'{', b'}') == Some(e - 1)
            {
                for (prop_name, val_s, val_e) in
                    extract_object_properties(code, self.lexed.code_only.as_str(), s + 1, e - 1)
                {
                    if prop_name == "variants" {
                        self.eval_cva_variants_object(val_s, val_e, ctx.deeper());
                    } else if prop_name == "compoundVariants" {
                        self.eval_cva_compound_variants(val_s, val_e, ctx.deeper());
                    }
                }
            }
        }
    }

    fn eval_cva_variants_object(&mut self, span_s: usize, span_e: usize, ctx: EvalCtx<'_>) {
        if ctx.depth > MAX_BINDING_DEPTH {
            return;
        }
        let code = &self.lexed.code_no_strings;
        let (s, e) = trim_span(self.lexed.code_only.as_bytes(), span_s, span_e);
        if s + 1 >= e
            || code.as_bytes()[s] != b'{'
            || find_matching_delim(code, s, b'{', b'}') != Some(e - 1)
        {
            return;
        }
        for (_, val_s, val_e) in
            extract_object_properties(code, &self.lexed.code_only, s + 1, e - 1)
        {
            let (vs, ve) = trim_span(self.lexed.code_only.as_bytes(), val_s, val_e);
            if vs + 1 < ve
                && code.as_bytes()[vs] == b'{'
                && find_matching_delim(code, vs, b'{', b'}') == Some(ve - 1)
            {
                self.eval_cva_variants_object(vs, ve, ctx.deeper());
            } else {
                self.eval_expr(vs, ve, ExprMode::ClassValue, ctx.deeper());
            }
        }
    }

    fn eval_cva_compound_variants(&mut self, span_s: usize, span_e: usize, ctx: EvalCtx<'_>) {
        if ctx.depth > MAX_BINDING_DEPTH {
            return;
        }
        let code = &self.lexed.code_no_strings;
        let (s, e) = trim_span(self.lexed.code_only.as_bytes(), span_s, span_e);
        if s + 1 >= e
            || code.as_bytes()[s] != b'['
            || find_matching_delim(code, s, b'[', b']') != Some(e - 1)
        {
            return;
        }
        for (item_s, item_e) in split_top_level_spans(code, s + 1, e - 1, b',') {
            let (is, ie) = trim_span(self.lexed.code_only.as_bytes(), item_s, item_e);
            if is + 1 < ie
                && code.as_bytes()[is] == b'{'
                && find_matching_delim(code, is, b'{', b'}') == Some(ie - 1)
            {
                for (prop, vs, ve) in
                    extract_object_properties(code, &self.lexed.code_only, is + 1, ie - 1)
                {
                    if prop == "class" || prop == "className" {
                        self.eval_expr(vs, ve, ExprMode::ClassValue, ctx.deeper());
                    }
                }
            }
        }
    }

    fn eval_expr(&mut self, raw_start: usize, raw_end: usize, mode: ExprMode, ctx: EvalCtx<'_>) {
        if ctx.depth > MAX_BINDING_DEPTH || raw_start >= raw_end {
            return;
        }
        let code = &self.lexed.code_no_strings;
        let code_only = &self.lexed.code_only;
        let (mut s, mut e) = trim_span(code_only.as_bytes(), raw_start, raw_end);
        if s >= e {
            return;
        }

        loop {
            let unwrapped = unwrap_outer_parens(code, code_only, s, e);
            if unwrapped == (s, e) {
                break;
            }
            s = unwrapped.0;
            e = unwrapped.1;
            if s >= e {
                return;
            }
        }

        let first_only = code_only.as_bytes()[s];
        let last_only = code_only.as_bytes()[e - 1];

        if matches!(first_only, b'"' | b'\'')
            && first_only == last_only
            && let Some(lit) = self.find_string_at(s)
            && lit.end_byte == e
        {
            self.emit_literal(lit, ctx.consumer_line, ctx.binding_name);
            return;
        }

        if first_only == b'`'
            && last_only == b'`'
            && is_single_template_literal(code, code_only, s, e)
        {
            self.eval_template_literal(s, e, ctx.deeper());
            return;
        }

        if let Some((q_pos, colon_pos)) = find_top_level_ternary(code, s, e) {
            self.eval_expr(q_pos + 1, colon_pos, mode, ctx.deeper());
            self.eval_expr(colon_pos + 1, e, mode, ctx.deeper());
            return;
        }

        let or_parts = split_top_level_two_char_op(code, s, e, &[b"||", b"??"]);
        if or_parts.len() > 1 {
            for (ps, pe) in or_parts {
                self.eval_expr(ps, pe, mode, ctx.deeper());
            }
            return;
        }

        let and_parts = split_top_level_two_char_op(code, s, e, &[b"&&"]);
        if and_parts.len() > 1 {
            if let Some(&(last_s, last_e)) = and_parts.last() {
                self.eval_expr(last_s, last_e, mode, ctx.deeper());
            }
            return;
        }

        let plus_parts = split_top_level_plus(code, s, e);
        if plus_parts.len() > 1 {
            for (ps, pe) in plus_parts {
                self.eval_expr(ps, pe, ExprMode::ClassValue, ctx.deeper());
            }
            return;
        }

        let stripped = strip_ts_postfix_assertion(code, code_only, s, e);
        if stripped != (s, e) {
            self.eval_expr(stripped.0, stripped.1, mode, ctx.deeper());
            return;
        }

        if code.as_bytes()[s] == b'[' && find_matching_delim(code, s, b'[', b']') == Some(e - 1) {
            for (elem_s, elem_e) in split_top_level_spans(code, s + 1, e - 1, b',') {
                self.eval_expr(elem_s, elem_e, mode, ctx.deeper());
            }
            return;
        }

        if mode == ExprMode::HelperArg
            && code.as_bytes()[s] == b'{'
            && find_matching_delim(code, s, b'{', b'}') == Some(e - 1)
        {
            self.eval_helper_object_keys(s + 1, e - 1, ctx.deeper());
            return;
        }

        if let Some((callee_s, callee_e, open_paren, close_paren)) = split_outer_call(code, s, e) {
            let callee = code[callee_s..callee_e].trim();
            let last_segment = callee.rsplit('.').next().unwrap_or(callee).trim();
            if CLASS_HELPERS.contains(&last_segment) {
                self.eval_helper_args(open_paren + 1, close_paren, ctx.deeper());
                return;
            }
            if last_segment == "cva" {
                self.eval_cva_args(open_paren + 1, close_paren, ctx.deeper());
                return;
            }
            if let Some(dot_rel) = find_top_level_last_dot(code, callee_s, callee_e) {
                let method = code[dot_rel + 1..callee_e].trim();
                if matches!(method, "join" | "trim" | "filter" | "concat") {
                    self.eval_expr(callee_s, dot_rel, ExprMode::ClassValue, ctx.deeper());
                    if method == "concat" {
                        for (arg_s, arg_e) in
                            split_top_level_spans(code, open_paren + 1, close_paren, b',')
                        {
                            self.eval_expr(arg_s, arg_e, ExprMode::ClassValue, ctx.deeper());
                        }
                    }
                    return;
                }
            }
            return;
        }

        if let Some((base_name, member_key)) = parse_member_or_index_access(code, code_only, s, e) {
            if let Some(rhs_range) = self.bindings.resolve(base_name, s)
                && !self.visited_bindings.contains(&rhs_range)
            {
                self.visited_bindings.push(rhs_range);
                self.eval_binding_member(
                    rhs_range,
                    member_key.as_deref(),
                    ctx.with_binding(base_name),
                );
                self.visited_bindings.pop();
            }
            return;
        }

        let ident = code[s..e].trim();
        if is_ascii_ident(ident)
            && let Some(rhs_range) = self.bindings.resolve(ident, s)
            && !self.visited_bindings.contains(&rhs_range)
        {
            self.visited_bindings.push(rhs_range);
            self.eval_expr(rhs_range.0, rhs_range.1, mode, ctx.with_binding(ident));
            self.visited_bindings.pop();
        }
    }

    fn eval_template_literal(&mut self, start: usize, end: usize, ctx: EvalCtx<'_>) {
        let code = &self.lexed.code_no_strings;
        let bytes = code.as_bytes();
        let mut interp_spans = Vec::new();
        let mut i = start + 1;
        while i + 1 < end {
            if bytes[i] == b'$'
                && bytes[i + 1] == b'{'
                && let Some(close) = find_matching_delim(code, i + 1, b'{', b'}')
                && close < end
            {
                interp_spans.push((i + 2, close));
                i = close + 1;
                continue;
            }
            i += 1;
        }

        for lit in &self.lexed.strings {
            if lit.start_byte < start || lit.end_byte > end {
                continue;
            }
            let in_interp = interp_spans
                .iter()
                .any(|&(is, ie)| lit.start_byte >= is && lit.end_byte <= ie);
            if !in_interp {
                self.emit_literal(lit, ctx.consumer_line, ctx.binding_name);
            }
        }

        for (is, ie) in interp_spans {
            self.eval_expr(is, ie, ExprMode::ClassValue, ctx.deeper());
        }
    }

    fn eval_helper_object_keys(&mut self, body_start: usize, body_end: usize, ctx: EvalCtx<'_>) {
        let code = &self.lexed.code_no_strings;
        let code_only = &self.lexed.code_only;
        for (entry_s, entry_e) in split_top_level_spans(code, body_start, body_end, b',') {
            let (es, ee) = trim_span(code_only.as_bytes(), entry_s, entry_e);
            if es >= ee {
                continue;
            }
            if let Some(colon) = find_top_level_byte(code, es, ee, b':') {
                let (ks, ke) = trim_span(code_only.as_bytes(), es, colon);
                if ks >= ke {
                    continue;
                }
                if code.as_bytes()[ks] == b'['
                    && find_matching_delim(code, ks, b'[', b']') == Some(ke - 1)
                {
                    self.eval_expr(ks + 1, ke - 1, ExprMode::ClassValue, ctx.deeper());
                } else if matches!(code_only.as_bytes()[ks], b'"' | b'\'')
                    && let Some(lit) = self.find_string_at(ks)
                    && lit.end_byte == ke
                {
                    self.emit_literal(lit, ctx.consumer_line, ctx.binding_name);
                }
            }
        }
    }

    fn eval_binding_member(
        &mut self,
        rhs_range: (usize, usize),
        member_key: Option<&str>,
        ctx: EvalCtx<'_>,
    ) {
        if ctx.depth > MAX_BINDING_DEPTH {
            return;
        }
        let code = &self.lexed.code_no_strings;
        let code_only = &self.lexed.code_only;
        let (mut s, mut e) = trim_span(code_only.as_bytes(), rhs_range.0, rhs_range.1);
        if s >= e {
            return;
        }
        loop {
            let unwrapped = unwrap_outer_parens_and_ts_suffix(code, code_only, s, e);
            if unwrapped == (s, e) {
                break;
            }
            s = unwrapped.0;
            e = unwrapped.1;
            if s >= e {
                return;
            }
        }
        if code.as_bytes()[s] == b'{' && find_matching_delim(code, s, b'{', b'}') == Some(e - 1) {
            for (prop, vs, ve) in extract_object_properties(code, code_only, s + 1, e - 1) {
                if member_key.is_none_or(|k| k == prop) {
                    self.eval_expr(vs, ve, ExprMode::ClassValue, ctx.deeper());
                }
            }
        } else if code.as_bytes()[s] == b'['
            && find_matching_delim(code, s, b'[', b']') == Some(e - 1)
        {
            for (elem_s, elem_e) in split_top_level_spans(code, s + 1, e - 1, b',') {
                self.eval_expr(elem_s, elem_e, ExprMode::ClassValue, ctx.deeper());
            }
        }
    }
}

fn is_class_prop_name(ident: &str) -> bool {
    ident == "className"
        || ident == "class"
        || (ident.len() > "ClassName".len() && ident.ends_with("ClassName"))
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

fn is_ascii_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty() && is_ident_start(bytes[0]) && bytes[1..].iter().all(|&b| is_ident_cont(b))
}

fn is_js_var_decl_prefix(code: &str, end: usize) -> bool {
    let prefix = code[..end].trim_end();
    for kw in ["const", "let", "var", "type", "interface"] {
        if let Some(before_kw) = prefix.strip_suffix(kw)
            && before_kw
                .bytes()
                .next_back()
                .is_none_or(|b| !is_ident_cont(b))
        {
            return true;
        }
    }
    false
}

fn is_inside_jsx_opening_tag(code: &str, code_only: &str, attr_start: usize) -> bool {
    let bytes = code.as_bytes();
    let only_bytes = code_only.as_bytes();
    let mut brace = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut i = attr_start;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'}' => brace += 1,
            b'{' => {
                if brace == 0 {
                    return false;
                }
                brace -= 1;
            }
            b')' => paren += 1,
            b'(' => {
                if paren == 0 {
                    return false;
                }
                paren -= 1;
            }
            b']' => bracket += 1,
            b'[' => {
                if bracket == 0 {
                    return false;
                }
                bracket -= 1;
            }
            b';' if brace == 0 && paren == 0 && bracket == 0 => return false,
            b'>' if brace == 0 && paren == 0 && bracket == 0 => {
                if i > 0 && bytes[i - 1] == b'=' {
                    continue;
                }
                if let Some(open_lt) = find_matching_generic_open_backward(bytes, i)
                    && open_lt > 0
                    && is_ident_cont(bytes[open_lt - 1])
                {
                    i = open_lt;
                    continue;
                }
                return false;
            }
            b'<' if brace == 0 && paren == 0 && bracket == 0 => {
                return only_bytes
                    .get(i + 1)
                    .is_some_and(|&next| is_ident_start(next));
            }
            _ => {}
        }
    }
    false
}

fn find_matching_generic_open_backward(bytes: &[u8], close_gt: usize) -> Option<usize> {
    let mut angle = 0usize;
    let mut brace = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut i = close_gt + 1;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'}' => brace += 1,
            b'{' => {
                if brace == 0 {
                    return None;
                }
                brace -= 1;
            }
            b')' => paren += 1,
            b'(' => {
                if paren == 0 {
                    return None;
                }
                paren -= 1;
            }
            b']' => bracket += 1,
            b'[' => {
                if bracket == 0 {
                    return None;
                }
                bracket -= 1;
            }
            b'>' if brace == 0 && paren == 0 && bracket == 0 => {
                if i > 0 && bytes[i - 1] == b'=' {
                    continue;
                }
                angle += 1;
            }
            b'<' if brace == 0 && paren == 0 && bracket == 0 => {
                angle = angle.saturating_sub(1);
                if angle == 0 {
                    return Some(i);
                }
            }
            b';' if brace == 0 && paren == 0 && bracket == 0 => return None,
            _ => {}
        }
    }
    None
}

fn is_object_literal_prop_position(code: &str, prop_start: usize) -> bool {
    let bytes = code.as_bytes();
    let mut before = prop_start;
    while before > 0 && bytes[before - 1].is_ascii_whitespace() {
        before -= 1;
    }
    if before == 0 || !matches!(bytes[before - 1], b'{' | b',') {
        return false;
    }
    let mut depth = 0isize;
    let mut i = prop_start;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'}' => depth += 1,
            b'{' => {
                if depth == 0 {
                    let prefix = code[..i].trim_end();
                    let header_start = prefix
                        .rfind([';', '{', '}'])
                        .map(|idx| idx + 1)
                        .unwrap_or(0);
                    let header = prefix[header_start..].trim();
                    if header.starts_with("interface ")
                        || header.starts_with("export interface ")
                        || header.starts_with("type ")
                        || header.starts_with("export type ")
                    {
                        return false;
                    }
                    if is_js_var_decl_prefix(code, i)
                        || ends_with_word(prefix, "import")
                        || ends_with_word(prefix, "as")
                        || ends_with_word(prefix, "satisfies")
                        || ends_with_word(prefix, "extends")
                        || ends_with_word(prefix, "implements")
                        || prefix.ends_with('<')
                    {
                        return false;
                    }
                    if let Some(stripped) = prefix.strip_suffix(':') {
                        let before_colon = stripped.trim_end();
                        if before_colon.ends_with('}')
                            || before_colon.ends_with(')')
                            || is_typed_var_decl_colon(before_colon)
                        {
                            return false;
                        }
                    }
                    if let Some(close_brace) = find_matching_delim(code, i, b'{', b'}') {
                        let mut after_close = close_brace + 1;
                        while after_close < bytes.len() && bytes[after_close].is_ascii_whitespace()
                        {
                            after_close += 1;
                        }
                        if after_close < bytes.len() {
                            if bytes[after_close] == b':' {
                                return false;
                            }
                            if bytes[after_close] == b'='
                                && bytes.get(after_close + 1) != Some(&b'=')
                                && bytes.get(after_close + 1) != Some(&b'>')
                            {
                                return false;
                            }
                        }
                    }
                    if is_inside_fn_param_parens(code, i) {
                        return false;
                    }
                    return true;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    false
}

fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word)
        .is_some_and(|rest| rest.bytes().next_back().is_none_or(|b| !is_ident_cont(b)))
}

fn is_typed_var_decl_colon(before_colon: &str) -> bool {
    let stmt_start = before_colon
        .rfind([';', '{', '}', '('])
        .map(|idx| idx + 1)
        .unwrap_or(0);
    let head = before_colon[stmt_start..].trim_start();
    let rest = head
        .strip_prefix("export ")
        .map(str::trim_start)
        .unwrap_or(head);
    for kw in ["const ", "let ", "var "] {
        if let Some(after_kw) = rest.strip_prefix(kw) {
            let trimmed = after_kw.trim();
            if is_ascii_ident(trimmed) {
                return true;
            }
        }
    }
    false
}

fn is_inside_fn_param_parens(code: &str, open_brace: usize) -> bool {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut brace = 0usize;
    let mut bracket = 0usize;
    let mut i = open_brace;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => paren += 1,
            b'(' => {
                if paren == 0 {
                    if let Some(close_paren) = find_matching_delim(code, i, b'(', b')') {
                        let before_paren = code[..i].trim_end();
                        let fn_head_start = before_paren
                            .rfind([';', '{', '}'])
                            .map(|idx| idx + 1)
                            .unwrap_or(0);
                        let fn_head = before_paren[fn_head_start..].trim();
                        if fn_head.starts_with("function")
                            || fn_head.starts_with("export function")
                            || fn_head.starts_with("export default function")
                            || fn_head.starts_with("async function")
                            || fn_head.starts_with("export async function")
                        {
                            return true;
                        }
                        if is_paren_followed_by_arrow_or_fn_body(code, close_paren + 1) {
                            return true;
                        }
                    }
                    return false;
                }
                paren -= 1;
            }
            b'}' => brace += 1,
            b'{' => {
                if brace == 0 {
                    return false;
                }
                brace -= 1;
            }
            b']' => bracket += 1,
            b'[' => {
                if bracket == 0 {
                    return false;
                }
                bracket -= 1;
            }
            b';' if paren == 0 && brace == 0 && bracket == 0 => return false,
            _ => {}
        }
    }
    false
}

fn is_paren_followed_by_arrow_or_fn_body(code: &str, start: usize) -> bool {
    let bytes = code.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i + 1 < bytes.len() && bytes[i] == b'=' && bytes[i + 1] == b'>' {
        return true;
    }
    if i < bytes.len() && bytes[i] == b':' {
        let mut paren = 0usize;
        let mut bracket = 0usize;
        let mut brace = 0usize;
        let mut angle = 0usize;
        i += 1;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => paren += 1,
                b')' => {
                    if paren == 0 {
                        return false;
                    }
                    paren -= 1;
                }
                b'[' => bracket += 1,
                b']' => bracket = bracket.saturating_sub(1),
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'<' => angle += 1,
                b'>' => {
                    if i > 0 && bytes[i - 1] == b'=' {
                        if paren == 0 && bracket == 0 && brace == 0 && angle == 0 {
                            return true;
                        }
                    } else {
                        angle = angle.saturating_sub(1);
                    }
                }
                b';' | b',' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                    return false;
                }
                _ => {}
            }
            i += 1;
        }
    }
    false
}

fn find_object_prop_value_end(code: &str, start: usize) -> usize {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => {
                if paren == 0 && bracket == 0 && brace == 0 {
                    break;
                }
                brace = brace.saturating_sub(1);
            }
            b',' | b';' if paren == 0 && bracket == 0 && brace == 0 => break,
            _ => {}
        }
        i += 1;
    }
    i
}

fn find_call_spans(code: &str, name: &str) -> Vec<(usize, usize, usize)> {
    let h = code.as_bytes();
    let w = name.as_bytes();
    let mut out = Vec::new();
    if w.is_empty() || h.len() < w.len() + 2 {
        return out;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let mut before = i;
            while before > 0 && h[before - 1].is_ascii_whitespace() {
                before -= 1;
            }
            let prefix = code[..before].trim_end();
            let is_fn_decl = prefix
                .strip_suffix("function")
                .is_some_and(|rest| rest.bytes().next_back().is_none_or(|b| !is_ident_cont(b)));
            if !is_fn_decl {
                let mut after = i + w.len();
                while after < h.len() && h[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < h.len()
                    && h[after] == b'('
                    && let Some(close) = find_matching_delim(code, after, b'(', b')')
                {
                    out.push((i, after, close));
                }
            }
        }
        i += 1;
    }
    out
}

fn collect_brace_scopes(code: &str) -> Vec<(usize, usize)> {
    let mut stack = Vec::new();
    let mut scopes = Vec::new();
    for (i, &b) in code.as_bytes().iter().enumerate() {
        match b {
            b'{' => stack.push(i),
            b'}' => {
                if let Some(open) = stack.pop() {
                    scopes.push((open, i + 1));
                }
            }
            _ => {}
        }
    }
    scopes
}

fn enclosing_scope_for_offset(
    scopes: &[(usize, usize)],
    pos: usize,
    total_len: usize,
) -> (usize, usize) {
    scopes
        .iter()
        .copied()
        .filter(|&(s, e)| s < pos && pos < e)
        .min_by_key(|&(s, e)| e - s)
        .unwrap_or((0, total_len))
}

fn collect_ts_fn_param_bindings(
    code: &str,
    code_only: &str,
    scopes: &[(usize, usize)],
    table: &mut StaticBindingTable,
) {
    let bytes = code.as_bytes();
    let kw = b"function";
    let mut i = 0usize;
    while i + kw.len() <= bytes.len() {
        if &bytes[i..i + kw.len()] == kw
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + kw.len())
            && let Some(open_paren) = find_next_byte_before_brace(code, i + kw.len(), b'(')
            && let Some(close_paren) = find_matching_delim(code, open_paren, b'(', b')')
            && let Some(body_open) = find_fn_body_open_brace(code, close_paren + 1)
            && let Some(&(_, body_end)) = scopes.iter().find(|&&(s, _)| s == body_open)
        {
            let params_slice = &code[open_paren + 1..close_paren];
            for name in extract_ts_param_names(params_slice) {
                table.insert(StaticBinding {
                    name,
                    def_offset: body_open,
                    scope_start: body_open,
                    scope_end: body_end,
                    require_prior_decl: false,
                    rhs_range: None,
                });
            }
        }
        i += 1;
    }

    let mut j = 0usize;
    while j + 1 < bytes.len() {
        if bytes[j] == b'=' && bytes[j + 1] == b'>' {
            let mut after = j + 2;
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            let body_span = if after < bytes.len() && bytes[after] == b'{' {
                scopes
                    .iter()
                    .find(|&&(s, _)| s == after)
                    .map(|&(s, e)| (s, e))
            } else if after < bytes.len() {
                let end = find_ts_stmt_end(code, code_only, after);
                if end > after {
                    Some((after, end))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((scope_start, scope_end)) = body_span {
                if let Some(close_paren) = find_arrow_param_close_paren(code, j) {
                    if let Some(open_paren) =
                        find_matching_open_backward(bytes, close_paren, b'(', b')')
                    {
                        let params_slice = &code[open_paren + 1..close_paren];
                        for name in extract_ts_param_names(params_slice) {
                            table.insert(StaticBinding {
                                name,
                                def_offset: scope_start,
                                scope_start,
                                scope_end,
                                require_prior_decl: false,
                                rhs_range: None,
                            });
                        }
                    }
                } else {
                    let mut before = j;
                    while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                        before -= 1;
                    }
                    let mut id_start = before;
                    while id_start > 0 && is_ident_cont(bytes[id_start - 1]) {
                        id_start -= 1;
                    }
                    if id_start < before {
                        table.insert(StaticBinding {
                            name: code[id_start..before].to_string(),
                            def_offset: scope_start,
                            scope_start,
                            scope_end,
                            require_prior_decl: false,
                            rhs_range: None,
                        });
                    }
                }
            }
        }
        j += 1;
    }
}

fn collect_ts_var_bindings(
    code: &str,
    code_only: &str,
    scopes: &[(usize, usize)],
    table: &mut StaticBindingTable,
) {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let kw_len = if bytes[i..].starts_with(b"const")
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + 5)
        {
            5
        } else if (bytes[i..].starts_with(b"let") || bytes[i..].starts_with(b"var"))
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + 3)
        {
            3
        } else {
            i += 1;
            continue;
        };

        let mut before = i;
        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        if before > 0 && bytes[before - 1] == b'.' {
            i += kw_len;
            continue;
        }

        let mut cur = i + kw_len;
        loop {
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if cur >= bytes.len() {
                break;
            }
            let (scope_start, scope_end) = enclosing_scope_for_offset(scopes, cur, code.len());
            let require_prior_decl = scope_start != 0;

            if matches!(bytes[cur], b'{' | b'[') {
                let close_ch = if bytes[cur] == b'{' { b'}' } else { b']' };
                if let Some(close) = find_matching_delim(code, cur, bytes[cur], close_ch) {
                    let mut names = Vec::new();
                    collect_ts_binding_names(&code[cur..=close], &mut names);
                    for name in names {
                        table.insert(StaticBinding {
                            name,
                            def_offset: cur,
                            scope_start,
                            scope_end,
                            require_prior_decl,
                            rhs_range: None,
                        });
                    }
                    cur = close + 1;
                    if let Some(eq_idx) = find_var_decl_equals(code, cur) {
                        cur = find_ts_var_init_end(code, code_only, eq_idx + 1);
                    }
                } else {
                    break;
                }
            } else if is_ident_start(bytes[cur]) {
                let name_start = cur;
                while cur < bytes.len() && is_ident_cont(bytes[cur]) {
                    cur += 1;
                }
                let name = &code[name_start..cur];
                let eq_pos = find_var_decl_equals(code, cur);
                if let Some(eq_idx) = eq_pos {
                    let rhs_start = eq_idx + 1;
                    let rhs_end = find_ts_var_init_end(code, code_only, rhs_start);
                    table.insert(StaticBinding {
                        name: name.to_string(),
                        def_offset: name_start,
                        scope_start,
                        scope_end,
                        require_prior_decl,
                        rhs_range: Some((rhs_start, rhs_end)),
                    });
                    cur = rhs_end;
                } else {
                    table.insert(StaticBinding {
                        name: name.to_string(),
                        def_offset: name_start,
                        scope_start,
                        scope_end,
                        require_prior_decl,
                        rhs_range: None,
                    });
                }
            } else {
                break;
            }

            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if cur < bytes.len() && bytes[cur] == b',' {
                cur += 1;
                continue;
            }
            break;
        }
        i = cur.max(i + kw_len);
    }
}

pub(crate) fn find_arrow_param_close_paren(code: &str, arrow_pos: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut before = arrow_pos;
    while before > 0 && bytes[before - 1].is_ascii_whitespace() {
        before -= 1;
    }
    if before > 0 && bytes[before - 1] == b')' {
        return Some(before - 1);
    }
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut angle = 0usize;
    let mut i = before;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => paren += 1,
            b'(' => {
                if paren == 0 {
                    return None;
                }
                paren -= 1;
            }
            b']' => bracket += 1,
            b'[' => {
                if bracket == 0 {
                    return None;
                }
                bracket -= 1;
            }
            b'}' => brace += 1,
            b'{' => {
                if brace == 0 {
                    return None;
                }
                brace -= 1;
            }
            b'>' if paren == 0 && bracket == 0 && brace == 0 => {
                if i > 0 && bytes[i - 1] == b'=' {
                    i -= 1;
                    continue;
                }
                angle += 1;
            }
            b'<' if paren == 0 && bracket == 0 && brace == 0 => {
                if angle == 0 {
                    return None;
                }
                angle -= 1;
            }
            b':' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                let mut prev = i;
                while prev > 0 && bytes[prev - 1].is_ascii_whitespace() {
                    prev -= 1;
                }
                if prev > 0 && bytes[prev - 1] == b')' {
                    return Some(prev - 1);
                }
                return None;
            }
            b';' | b'=' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                return None;
            }
            _ => {}
        }
    }
    None
}

fn find_var_decl_equals(code: &str, start: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut angle = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => {
                if paren == 0 {
                    return None;
                }
                paren -= 1;
            }
            b'[' => bracket += 1,
            b']' => {
                if bracket == 0 {
                    return None;
                }
                bracket -= 1;
            }
            b'{' => brace += 1,
            b'}' => {
                if brace == 0 {
                    return None;
                }
                brace -= 1;
            }
            b'<' => angle += 1,
            b'>' => {
                if i > 0 && bytes[i - 1] == b'=' {
                    i += 1;
                    continue;
                }
                angle = angle.saturating_sub(1);
            }
            b'=' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                if bytes.get(i + 1) != Some(&b'=') && bytes.get(i + 1) != Some(&b'>') {
                    return Some(i);
                }
                return None;
            }
            b';' | b',' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn find_ts_stmt_end(code_no_strings: &str, code_only: &str, start: usize) -> usize {
    find_ts_expr_boundary(code_no_strings, code_only, start, false)
}

fn find_ts_var_init_end(code_no_strings: &str, code_only: &str, start: usize) -> usize {
    find_ts_expr_boundary(code_no_strings, code_only, start, true)
}

fn find_ts_expr_boundary(
    code_no_strings: &str,
    code_only: &str,
    start: usize,
    stop_at_comma: bool,
) -> usize {
    let bytes = code_no_strings.as_bytes();
    let only_bytes = code_only.as_bytes();
    let len = bytes.len().min(only_bytes.len());
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut quote: Option<u8> = None;
    let mut in_template_text = false;
    let mut template_interp_braces: Vec<usize> = Vec::new();
    let mut i = start;
    while i < len {
        if let Some(q) = quote {
            if only_bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if only_bytes[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if in_template_text {
            if only_bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if only_bytes[i] == b'`' {
                in_template_text = false;
                i += 1;
                continue;
            }
            if only_bytes[i] == b'$' && only_bytes.get(i + 1) == Some(&b'{') {
                template_interp_braces.push(brace);
                brace += 1;
                in_template_text = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }

        match only_bytes[i] {
            b'\'' | b'"' => {
                quote = Some(only_bytes[i]);
                i += 1;
                continue;
            }
            b'`' => {
                in_template_text = true;
                i += 1;
                continue;
            }
            _ => {}
        }

        match bytes[i] {
            b'(' => paren += 1,
            b')' => {
                if paren == 0 {
                    return i;
                }
                paren -= 1;
            }
            b'[' => bracket += 1,
            b']' => {
                if bracket == 0 {
                    return i;
                }
                bracket -= 1;
            }
            b'{' => brace += 1,
            b'}' => {
                if brace == 0 {
                    return i;
                }
                brace -= 1;
                if template_interp_braces.last().copied() == Some(brace) {
                    template_interp_braces.pop();
                    in_template_text = true;
                }
            }
            b';' if paren == 0 && bracket == 0 && brace == 0 => return i,
            b',' if stop_at_comma && paren == 0 && bracket == 0 && brace == 0 => return i,
            b'\n'
                if paren == 0
                    && bracket == 0
                    && brace == 0
                    && is_asi_statement_boundary(only_bytes, start, i) =>
            {
                return i;
            }
            _ => {}
        }
        i += 1;
    }
    len
}

fn is_asi_statement_boundary(only_bytes: &[u8], start: usize, nl_pos: usize) -> bool {
    let mut prev = nl_pos;
    while prev > start && matches!(only_bytes[prev - 1], b' ' | b'\t' | b'\r') {
        prev -= 1;
    }
    if prev == start {
        return false;
    }
    let prev_b = only_bytes[prev - 1];
    if matches!(
        prev_b,
        b'=' | b'?'
            | b':'
            | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b','
            | b'|'
            | b'&'
            | b'.'
            | b'('
            | b'['
            | b'{'
    ) {
        return false;
    }
    if prev_b == b'>' && prev >= 2 && only_bytes[prev - 2] == b'=' {
        return false;
    }

    let mut next = nl_pos + 1;
    while next < only_bytes.len() && only_bytes[next].is_ascii_whitespace() {
        next += 1;
    }
    if next >= only_bytes.len() {
        return true;
    }
    let next_b = only_bytes[next];
    if matches!(next_b, b'?' | b':' | b'.' | b'+') {
        return false;
    }
    if (next_b == b'&' && only_bytes.get(next + 1) == Some(&b'&'))
        || (next_b == b'|' && only_bytes.get(next + 1) == Some(&b'|'))
    {
        return false;
    }
    true
}

fn trim_span(bytes: &[u8], mut s: usize, mut e: usize) -> (usize, usize) {
    while s < e && bytes[s].is_ascii_whitespace() {
        s += 1;
    }
    while e > s && bytes[e - 1].is_ascii_whitespace() {
        e -= 1;
    }
    (s, e)
}

fn unwrap_outer_parens(code: &str, code_only: &str, start: usize, end: usize) -> (usize, usize) {
    let (s, e) = trim_span(code_only.as_bytes(), start, end);
    if s >= e {
        return (s, e);
    }
    if code.as_bytes()[s] == b'(' && find_matching_delim(code, s, b'(', b')') == Some(e - 1) {
        return trim_span(code_only.as_bytes(), s + 1, e - 1);
    }
    (s, e)
}

fn strip_ts_postfix_assertion(
    code: &str,
    code_only: &str,
    start: usize,
    end: usize,
) -> (usize, usize) {
    let (s, mut e) = trim_span(code_only.as_bytes(), start, end);
    if s >= e {
        return (s, e);
    }
    if code.as_bytes()[e - 1] == b'!' && code_only.as_bytes()[e - 1] == b'!' {
        e -= 1;
        return trim_span(code_only.as_bytes(), s, e);
    }
    if let Some(kw_pos) = find_top_level_word(code, s, e, &["as", "satisfies"]) {
        return trim_span(code_only.as_bytes(), s, kw_pos);
    }
    (s, e)
}

fn unwrap_outer_parens_and_ts_suffix(
    code: &str,
    code_only: &str,
    start: usize,
    end: usize,
) -> (usize, usize) {
    let unwrapped = unwrap_outer_parens(code, code_only, start, end);
    if unwrapped != (start, end) {
        return unwrapped;
    }
    strip_ts_postfix_assertion(code, code_only, start, end)
}

fn find_top_level_word(code: &str, start: usize, end: usize, words: &[&str]) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if paren == 0 && bracket == 0 && brace == 0 => {
                for &w in words {
                    let wb = w.as_bytes();
                    if i + wb.len() <= end
                        && &bytes[i..i + wb.len()] == wb
                        && is_word_start(bytes, i)
                        && is_word_end(bytes, i + wb.len())
                    {
                        return Some(i);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn is_single_template_literal(code: &str, code_only: &str, start: usize, end: usize) -> bool {
    let only_bytes = code_only.as_bytes();
    let code_bytes = code.as_bytes();
    let mut i = start + 1;
    while i < end - 1 {
        if only_bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if code_bytes[i] == b'$'
            && code_bytes.get(i + 1) == Some(&b'{')
            && let Some(close) = find_matching_delim(code, i + 1, b'{', b'}')
            && close < end
        {
            i = close + 1;
            continue;
        }
        if only_bytes[i] == b'`' {
            return false;
        }
        i += 1;
    }
    true
}

fn find_top_level_ternary(code: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'?' if paren == 0 && bracket == 0 && brace == 0 => {
                let is_opt_or_null = (i > start && bytes[i - 1] == b'?')
                    || (i + 1 < end && matches!(bytes[i + 1], b'?' | b'.'));
                if !is_opt_or_null && let Some(colon) = find_matching_ternary_colon(bytes, i, end) {
                    return Some((i, colon));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_matching_ternary_colon(bytes: &[u8], q_pos: usize, end: usize) -> Option<usize> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut nested = 0usize;
    let mut i = q_pos + 1;
    while i < end {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'?' if paren == 0 && bracket == 0 && brace == 0 => {
                let is_opt_or_null = (i > q_pos && bytes[i - 1] == b'?')
                    || (i + 1 < end && matches!(bytes[i + 1], b'?' | b'.'));
                if !is_opt_or_null {
                    nested += 1;
                }
            }
            b':' if paren == 0 && bracket == 0 && brace == 0 => {
                if nested == 0 {
                    return Some(i);
                }
                nested -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_top_level_two_char_op(
    code: &str,
    start: usize,
    end: usize,
    ops: &[&[u8; 2]],
) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut seg_start = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if paren == 0
                && bracket == 0
                && brace == 0
                && i + 1 < end
                && ops.iter().any(|op| &bytes[i..i + 2] == *op) =>
            {
                out.push((seg_start, i));
                i += 2;
                seg_start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out.push((seg_start, end));
    out
}

fn split_top_level_plus(code: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut seg_start = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'+' if paren == 0 && bracket == 0 && brace == 0 => {
                let prev_plus = i > start && bytes[i - 1] == b'+';
                let next_plus = i + 1 < end && bytes[i + 1] == b'+';
                if !prev_plus && !next_plus {
                    out.push((seg_start, i));
                    seg_start = i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out.push((seg_start, end));
    out
}

fn split_outer_call(code: &str, start: usize, end: usize) -> Option<(usize, usize, usize, usize)> {
    let bytes = code.as_bytes();
    if end <= start || bytes[end - 1] != b')' {
        return None;
    }
    let open = find_matching_open_backward(bytes, end - 1, b'(', b')')?;
    if open <= start {
        return None;
    }
    let callee = code[start..open].trim();
    if callee.is_empty() {
        return None;
    }
    Some((start, open, open, end - 1))
}

fn find_top_level_last_dot(code: &str, start: usize, end: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut last = None;
    for (i, &b) in bytes.iter().enumerate().take(end).skip(start) {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'.' if paren == 0 && bracket == 0 && brace == 0 => last = Some(i),
            _ => {}
        }
    }
    last
}

fn parse_member_or_index_access<'a>(
    code: &'a str,
    code_only: &'a str,
    start: usize,
    end: usize,
) -> Option<(&'a str, Option<String>)> {
    let bytes = code.as_bytes();
    if end > start && bytes[end - 1] == b']' {
        let open = find_matching_open_backward(bytes, end - 1, b'[', b']')?;
        if open <= start {
            return None;
        }
        let base = code[start..open].trim();
        if is_ascii_ident(base) {
            let idx_raw = code_only[open + 1..end - 1].trim();
            let key = idx_raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| {
                    idx_raw
                        .strip_prefix('\'')
                        .and_then(|s| s.strip_suffix('\''))
                })
                .map(ToString::to_string);
            return Some((base, key));
        }
    }
    if let Some(dot) = find_top_level_last_dot(code, start, end) {
        let base = code[start..dot].trim();
        let prop = code[dot + 1..end].trim();
        if is_ascii_ident(base) && is_ascii_ident(prop) {
            return Some((base, Some(prop.to_string())));
        }
    }
    None
}

fn extract_object_properties(
    code: &str,
    code_only: &str,
    body_start: usize,
    body_end: usize,
) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    for (es, ee) in split_top_level_spans(code, body_start, body_end, b',') {
        let (s, e) = trim_span(code_only.as_bytes(), es, ee);
        if s >= e {
            continue;
        }
        if let Some(colon) = find_top_level_byte(code, s, e, b':') {
            let key_raw = code_only[s..colon].trim();
            let key = key_raw
                .strip_prefix('"')
                .and_then(|k| k.strip_suffix('"'))
                .or_else(|| {
                    key_raw
                        .strip_prefix('\'')
                        .and_then(|k| k.strip_suffix('\''))
                })
                .unwrap_or(key_raw);
            if !key.is_empty() {
                out.push((key.to_string(), colon + 1, e));
            }
        }
    }
    out
}

fn split_top_level_spans(code: &str, start: usize, end: usize, sep: u8) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut seg_start = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (i, &b) in bytes.iter().enumerate().take(end).skip(start) {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if b == sep && paren == 0 && bracket == 0 && brace == 0 => {
                out.push((seg_start, i));
                seg_start = i + 1;
            }
            _ => {}
        }
    }
    if seg_start <= end {
        out.push((seg_start, end));
    }
    out
}

fn find_top_level_byte(code: &str, start: usize, end: usize, target: u8) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (i, &b) in bytes.iter().enumerate().take(end).skip(start) {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if b == target && paren == 0 && bracket == 0 && brace == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn find_matching_delim(code: &str, open_pos: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut i = open_pos;
    while i < bytes.len() {
        if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_matching_open_backward(
    bytes: &[u8],
    close_pos: usize,
    open: u8,
    close: u8,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = close_pos + 1;
    while i > 0 {
        i -= 1;
        if bytes[i] == close {
            depth += 1;
        } else if bytes[i] == open {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn find_next_byte_before_brace(code: &str, start: usize, target: u8) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == target {
            return Some(i);
        }
        if matches!(bytes[i], b'{' | b'}' | b';') {
            return None;
        }
        i += 1;
    }
    None
}

fn find_fn_body_open_brace(code: &str, start: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut i = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut angle = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'<' => angle += 1,
            b'>' => angle = angle.saturating_sub(1),
            b'{' if paren == 0 && bracket == 0 && angle == 0 => return Some(i),
            b';' | b'=' if paren == 0 && bracket == 0 && angle == 0 => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_ts_param_names(params_slice: &str) -> Vec<String> {
    let mut names = Vec::new();
    for (s, e) in split_top_level_spans(params_slice, 0, params_slice.len(), b',') {
        let trimmed = params_slice[s..e].trim();
        if trimmed.is_empty() {
            continue;
        }
        let without_default = split_top_level_once(trimmed, b'=')
            .map(|(l, _)| l)
            .unwrap_or(trimmed);
        let pattern = split_top_level_once(without_default, b':')
            .map(|(l, _)| l.trim())
            .unwrap_or(without_default.trim());
        collect_ts_binding_names(pattern, &mut names);
    }
    names
}

fn split_top_level_once(s: &str, needle: u8) -> Option<(&str, &str)> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ if b == needle && paren == 0 && bracket == 0 && brace == 0 => {
                return Some((&s[..i], &s[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

fn collect_ts_binding_names(pattern: &str, out: &mut Vec<String>) {
    let trimmed = pattern.trim().trim_start_matches("...");
    if let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        for (s, e) in split_top_level_spans(inner, 0, inner.len(), b',') {
            let entry = inner[s..e].trim();
            if entry.is_empty() {
                continue;
            }
            let without_default = split_top_level_once(entry, b'=')
                .map(|(l, _)| l.trim())
                .unwrap_or(entry);
            if let Some((_, alias)) = split_top_level_once(without_default, b':') {
                collect_ts_binding_names(alias, out);
            } else {
                collect_ts_binding_names(without_default, out);
            }
        }
        return;
    }
    if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        for (s, e) in split_top_level_spans(inner, 0, inner.len(), b',') {
            let without_default = split_top_level_once(inner[s..e].trim(), b'=')
                .map(|(l, _)| l.trim())
                .unwrap_or(inner[s..e].trim());
            collect_ts_binding_names(without_default, out);
        }
        return;
    }
    let clean = trimmed.trim_end_matches('?').trim();
    if is_ascii_ident(clean) {
        out.push(clean.to_string());
    }
}
