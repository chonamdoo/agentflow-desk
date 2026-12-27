use std::collections::{BTreeMap, BTreeSet};

use super::{ClientHttpCall, normalize_api_path};
use crate::lexer::{Language, LexedFile, lex_code_scan};
use crate::repo_guards::ts_tok::decode_quoted_escapes;

#[derive(Debug, Clone)]
pub(crate) enum WebTokKind {
    Ident(String),
    Str(String),
    Template(Vec<TemplatePart>),
    Num,
    Regex,
    OptChain,
    Nullish,
    Arrow,
    Punct(u8),
}

#[derive(Debug, Clone)]
pub(crate) enum TemplatePart {
    Text(String),
    Expr(Vec<WebTok>),
}

#[derive(Debug, Clone)]
pub(crate) struct WebTok {
    pub(crate) offset: usize,
    pub(crate) kind: WebTokKind,
}

impl WebTok {
    pub(crate) fn ident(&self) -> Option<&str> {
        match &self.kind {
            WebTokKind::Ident(s) => Some(s.as_str()),
            _ => None,
        }
    }
    pub(crate) fn is_ident(&self, s: &str) -> bool {
        self.ident() == Some(s)
    }
    pub(crate) fn is_punct(&self, ch: u8) -> bool {
        matches!(self.kind, WebTokKind::Punct(c) if c == ch)
    }
}

pub(crate) fn tok_ident(toks: &[WebTok], idx: usize) -> Option<&str> {
    toks.get(idx).and_then(WebTok::ident)
}
pub(crate) fn tok_punct(toks: &[WebTok], idx: usize, ch: u8) -> bool {
    toks.get(idx).is_some_and(|t| t.is_punct(ch))
}

const ORIGIN_NAMES: &[&str] = &["origin", "serverOrigin", "baseUrl", "apiOrigin"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetcherMethod {
    Get,
    Post,
    Call,
    Raw,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
    Text(String),
    Origin,
    QueryOnly,
}

#[derive(Debug, Clone)]
enum ArgBinding {
    Omitted,
    Provided(Vec<Val>),
}

#[derive(Debug, Clone)]
struct PathHelper {
    params: Vec<String>,
    body: Vec<WebTok>,
}

#[derive(Debug, Clone)]
struct FetchWrapper {
    path_param_idx: usize,
    init_param_idx: Option<usize>,
    url_prefix: String,
    default_method: Option<String>,
    needs_api_prefix: bool,
}

#[derive(Debug, Clone)]
enum InitSpec {
    NoMethod,
    Methods(Vec<String>),
    Unknown,
}

#[derive(Debug, Clone)]
enum Binding {
    FetcherVar,
    FetcherMethod(FetcherMethod),
    Value(Vec<Val>),
    InitOptions(InitSpec),
    PathHelper(PathHelper),
    FetchWrapper(Vec<FetchWrapper>),
}

#[derive(Default)]
pub(crate) struct Delims {
    pub(crate) paren: usize,
    pub(crate) bracket: usize,
    pub(crate) brace: usize,
    pub(crate) angle: usize,
}

impl Delims {
    pub(crate) fn is_top(&self, track_angle: bool) -> bool {
        self.paren == 0 && self.bracket == 0 && self.brace == 0 && (!track_angle || self.angle == 0)
    }

    pub(crate) fn step(&mut self, t: &WebTok, track_angle: bool) -> bool {
        match t.kind {
            WebTokKind::Punct(b'(') => self.paren += 1,
            WebTokKind::Punct(b')') if self.paren == 0 => return false,
            WebTokKind::Punct(b')') => self.paren -= 1,
            WebTokKind::Punct(b'[') => self.bracket += 1,
            WebTokKind::Punct(b']') => self.bracket = self.bracket.saturating_sub(1),
            WebTokKind::Punct(b'{') => self.brace += 1,
            WebTokKind::Punct(b'}') if self.brace == 0 => return false,
            WebTokKind::Punct(b'}') => self.brace -= 1,
            WebTokKind::Punct(b'<') if track_angle => self.angle += 1,
            WebTokKind::Punct(b'>') if track_angle => self.angle = self.angle.saturating_sub(1),
            _ => {}
        }
        true
    }
}

struct Context {
    scopes: Vec<(BTreeMap<String, Binding>, bool)>,
    pending_fetcher_params: Vec<String>,
    pending_skip_wrapper_body: bool,
    suppressed_call_offsets: BTreeSet<usize>,
}

impl Context {
    fn push_scope(&mut self) {
        let bindings = self
            .pending_fetcher_params
            .drain(..)
            .map(|n| (n, Binding::FetcherVar))
            .collect();
        self.scopes.push((
            bindings,
            std::mem::take(&mut self.pending_skip_wrapper_body),
        ));
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }
    fn bind(&mut self, name: String, b: Binding) {
        self.scopes.last_mut().expect("root").0.insert(name, b);
    }
    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|s| s.0.get(name))
    }
}

struct ScanOut<'a> {
    lex: &'a LexedFile,
    rel: &'a str,
    calls: &'a mut Vec<(ClientHttpCall, usize)>,
}

impl ScanOut<'_> {
    fn emit_pairs(&mut self, methods: &[String], paths: &[String], offset: usize) {
        let line = self.lex.line_of_offset(offset);
        for m in methods {
            for p in paths {
                self.calls.push((
                    ClientHttpCall {
                        client: "web".into(),
                        method: m.clone(),
                        path: p.clone(),
                        source_file: self.rel.into(),
                        line,
                    },
                    offset,
                ));
            }
        }
    }
}

pub(crate) struct WebFileCalls {
    pub(crate) lex: LexedFile,
    pub(crate) toks: Vec<WebTok>,
    pub(crate) calls: Vec<(ClientHttpCall, usize)>,
}

pub(crate) fn extract_web_calls_with_offsets(
    src: &str,
    rel_path: &str,
) -> Result<WebFileCalls, String> {
    let lex = lex_code_scan(
        Language::TsJs {
            is_jsx: rel_path.ends_with(".tsx") || rel_path.ends_with(".jsx"),
        },
        src,
    );
    let mut masked = lex.code_only.as_bytes().to_vec();
    for j in &lex.jsx_texts {
        let end = j.end_byte.min(masked.len());
        for b in &mut masked[j.start_byte.min(end)..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    }
    let toks = tokenize_bytes(&masked, 0, 0);
    let mut ctx = Context {
        scopes: vec![(BTreeMap::new(), false)],
        pending_fetcher_params: Vec::new(),
        pending_skip_wrapper_body: false,
        suppressed_call_offsets: BTreeSet::new(),
    };
    let mut calls = Vec::new();
    let mut out = ScanOut {
        lex: &lex,
        rel: rel_path,
        calls: &mut calls,
    };
    scan_tokens(&toks, &mut ctx, &mut out);
    Ok(WebFileCalls { lex, toks, calls })
}

pub fn extract_web_calls(src: &str, rel_path: &str) -> Result<Vec<ClientHttpCall>, String> {
    let extracted = extract_web_calls_with_offsets(src, rel_path)?;
    Ok(extracted.calls.into_iter().map(|(c, _)| c).collect())
}

fn tokenize_bytes(bytes: &[u8], base_offset: usize, depth: usize) -> Vec<WebTok> {
    if depth > 16 {
        return Vec::new();
    }
    let (mut out, mut i) = (Vec::new(), 0usize);
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let offset = base_offset + i;
        let kind = if b == b'"' || b == b'\'' {
            let (s, next) = scan_quoted(bytes, i, b);
            i = next;
            WebTokKind::Str(s)
        } else if b == b'`' {
            let (parts, next) = scan_template(bytes, i + 1, base_offset, depth + 1);
            i = next;
            WebTokKind::Template(parts)
        } else if b == b'/'
            && can_start_regex(out.last())
            && let Some(next) = scan_regex_end(bytes, i)
        {
            i = next;
            WebTokKind::Regex
        } else if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            WebTokKind::Ident(String::from_utf8_lossy(&bytes[start..i]).into_owned())
        } else if b.is_ascii_digit() {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            WebTokKind::Num
        } else if b == b'?'
            && bytes.get(i + 1) == Some(&b'.')
            && !bytes.get(i + 2).is_some_and(u8::is_ascii_digit)
        {
            i += 2;
            WebTokKind::OptChain
        } else if b == b'?' && bytes.get(i + 1) == Some(&b'?') {
            i += 2;
            WebTokKind::Nullish
        } else if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            WebTokKind::Arrow
        } else {
            i += 1;
            WebTokKind::Punct(b)
        };
        out.push(WebTok { offset, kind });
    }
    out
}

fn push_escaped_byte(bytes: &[u8], i: &mut usize, raw: &mut Vec<u8>) {
    raw.push(b'\\');
    if let Some(&esc) = bytes.get(*i + 1) {
        raw.push(esc);
    }
    *i = (*i + 2).min(bytes.len());
}

fn decode_bytes(raw: &[u8]) -> String {
    decode_quoted_escapes(&String::from_utf8_lossy(raw), false)
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> (String, usize) {
    let (mut i, mut raw) = (start + 1, Vec::new());
    while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
        if bytes[i] == b'\\' {
            push_escaped_byte(bytes, &mut i, &mut raw);
        } else if bytes[i] == quote {
            i += 1;
            break;
        } else {
            raw.push(bytes[i]);
            i += 1;
        }
    }
    (decode_bytes(&raw), i)
}

fn scan_template(
    bytes: &[u8],
    mut i: usize,
    base: usize,
    depth: usize,
) -> (Vec<TemplatePart>, usize) {
    if depth > 16 {
        return (Vec::new(), bytes.len());
    }
    let (mut parts, mut text) = (Vec::new(), Vec::new());
    while i < bytes.len() {
        let cur = bytes[i];
        if cur == b'\\' {
            push_escaped_byte(bytes, &mut i, &mut text);
        } else if cur == b'$' && bytes.get(i + 1) == Some(&b'{') {
            if !text.is_empty() {
                parts.push(TemplatePart::Text(decode_bytes(&text)));
                text.clear();
            }
            let es = i + 2;
            let ee = find_template_expr_end(bytes, es, depth + 1);
            parts.push(TemplatePart::Expr(tokenize_bytes(
                &bytes[es..ee],
                base + es,
                depth + 1,
            )));
            i = (ee + 1).min(bytes.len());
        } else if cur == b'`' {
            i += 1;
            break;
        } else {
            text.push(cur);
            i += 1;
        }
    }
    if !text.is_empty() {
        parts.push(TemplatePart::Text(decode_bytes(&text)));
    }
    (parts, i)
}

fn find_template_expr_end(bytes: &[u8], mut i: usize, depth: usize) -> usize {
    if depth > 16 {
        return bytes.len();
    }
    let (mut bd, mut prev) = (1usize, b'{');
    while i < bytes.len() {
        let cur = bytes[i];
        if cur == b'"' || cur == b'\'' {
            i = scan_quoted(bytes, i, cur).1;
            prev = b'"';
        } else if cur == b'`' {
            i = scan_template(bytes, i + 1, 0, depth + 1).1;
            prev = b'`';
        } else if cur == b'/'
            && matches!(prev, b'{' | b'(' | b'[' | b',' | b':' | b'=' | b'?' | b'!')
            && let Some(next) = scan_regex_end(bytes, i)
        {
            i = next;
            prev = b'/';
        } else {
            if cur == b'{' {
                bd += 1;
            } else if cur == b'}' {
                bd -= 1;
                if bd == 0 {
                    return i;
                }
            }
            if !cur.is_ascii_whitespace() {
                prev = cur;
            }
            i += 1;
        }
    }
    bytes.len()
}

fn can_start_regex(prev: Option<&WebTok>) -> bool {
    const KW: &[&str] = &[
        "return",
        "throw",
        "case",
        "default",
        "typeof",
        "void",
        "delete",
        "await",
        "yield",
        "in",
        "instanceof",
        "new",
        "else",
    ];
    match prev.map(|t| &t.kind) {
        None | Some(WebTokKind::Arrow | WebTokKind::Regex | WebTokKind::Nullish) => true,
        Some(WebTokKind::Punct(p)) => !matches!(p, b')' | b']' | b'}' | b'>' | b'<'),
        Some(WebTokKind::Ident(s)) => KW.contains(&s.as_str()),
        _ => false,
    }
}

fn scan_regex_end(bytes: &[u8], start: usize) -> Option<usize> {
    let (mut i, mut in_class) = (start + 1, false);
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => return None,
            b'\\' => i += 2,
            b'[' => {
                in_class = true;
                i += 1;
            }
            b']' => {
                in_class = false;
                i += 1;
            }
            b'/' if !in_class => {
                let mut end = i + 1;
                while bytes.get(end).is_some_and(u8::is_ascii_alphabetic) {
                    end += 1;
                }
                return Some(end);
            }
            _ => i += 1,
        }
    }
    None
}

fn scan_tokens(toks: &[WebTok], ctx: &mut Context, out: &mut ScanOut<'_>) {
    let mut i = 0usize;
    while i < toks.len() {
        if let Some(next) = try_skip_type_decl(toks, i, out.lex) {
            i = next;
            continue;
        }
        if matches!(tok_ident(toks, i), Some("const" | "let" | "var"))
            && let Some(step) = process_var_decl(toks, i, ctx, out)
        {
            i = step;
            continue;
        }
        if let Some(body_start) = try_process_fn_decl(toks, i, ctx) {
            i = body_start;
            continue;
        }
        if tok_punct(toks, i, b'(')
            && let Some(close) = matching_delim(toks, i, b'(', b')')
            && let Some(arrow_pos) = find_arrow_after_params(toks, close + 1)
            && tok_punct(toks, arrow_pos + 1, b'{')
        {
            bind_fetcher_params_into_pending(&toks[i + 1..close], ctx);
        }
        if matches!(toks[i].kind, WebTokKind::Punct(b'{' | b'}')) {
            if tok_punct(toks, i, b'{') {
                ctx.push_scope();
            } else {
                ctx.pop_scope();
            }
            i += 1;
            continue;
        }
        if let Some(name) = tok_ident(toks, i)
            && !is_prop_access(toks, i)
            && !(i > 0
                && matches!(
                    tok_ident(toks, i - 1),
                    Some("const" | "let" | "var" | "function")
                ))
            && (i == 0
                || matches!(toks[i - 1].kind, WebTokKind::Punct(b';' | b'{' | b'}'))
                || out.lex.line_of_offset(toks[i].offset)
                    != out.lex.line_of_offset(toks[i - 1].offset))
            && tok_punct(toks, i + 1, b'=')
            && !tok_punct(toks, i + 2, b'=')
            && !matches!(toks.get(i + 2).map(|t| &t.kind), Some(WebTokKind::Arrow))
            && matches!(
                ctx.lookup(name),
                Some(Binding::Value(_) | Binding::InitOptions(_))
            )
        {
            let rhs_end = find_top_level_stop(toks, i + 2, b";,", false);
            let rhs = &toks[i + 2..rhs_end];
            let binding = if matches!(ctx.lookup(name), Some(Binding::InitOptions(_))) {
                Binding::InitOptions(eval_init_spec(rhs, ctx, 0))
            } else {
                Binding::Value(eval_expr(rhs, ctx, &BTreeMap::new(), 0))
            };
            ctx.bind(name.to_string(), binding);
        }
        try_extract_call_at(toks, i, ctx, out);
        i += 1;
    }
}

fn try_skip_type_decl(toks: &[WebTok], i: usize, lex: &LexedFile) -> Option<usize> {
    let id = tok_ident(toks, i)?;
    if !matches!(id, "interface" | "type") || tok_ident(toks, i + 1).is_none() {
        return None;
    }
    let mut j = i + 2;
    if tok_punct(toks, j, b'<')
        && let Some(gt) = matching_angle_close(toks, j)
    {
        j = gt + 1;
    }
    if id == "interface"
        && (tok_punct(toks, j, b'{')
            || matches!(tok_ident(toks, j), Some("extends" | "implements")))
    {
        let brace = find_top_level_stop(toks, j, b"{;", true);
        return matching_delim(toks, brace, b'{', b'}').map(|c| c + 1);
    }
    if id == "type" && tok_punct(toks, j, b'=') {
        let mut d = Delims::default();
        for (idx, t) in toks.iter().enumerate().skip(j + 1) {
            if d.is_top(false) && t.is_punct(b';') {
                return Some(idx + 1);
            }
            if d.is_top(false)
                && let Some(c) = matching_delim(toks, idx, b'{', b'}')
            {
                let next = c + 1;
                let same = toks.get(next).is_some_and(|n| {
                    lex.line_of_offset(n.offset) == lex.line_of_offset(toks[c].offset)
                });
                if next >= toks.len()
                    || tok_punct(toks, next, b';')
                    || (!same && !matches!(toks[next].kind, WebTokKind::Punct(b'|' | b'&')))
                {
                    return Some(next + usize::from(tok_punct(toks, next, b';')));
                }
            }
            if !d.step(t, false) {
                return Some(idx);
            }
        }
        return Some(toks.len());
    }
    None
}

fn extract_param_names(param_toks: &[WebTok]) -> Vec<String> {
    split_top_level(param_toks, b',', true)
        .into_iter()
        .filter_map(|p| tok_ident(p, 0).map(str::to_string))
        .collect()
}

fn register_block_fn(
    name: &str,
    param_toks: &[WebTok],
    body: &[WebTok],
    ctx: &mut Context,
) -> bool {
    if name == "createFetcher" {
        ctx.pending_skip_wrapper_body = true;
        return false;
    }
    let mut trimmed = body;
    while trimmed.last().is_some_and(|t| t.is_punct(b';')) {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    if tok_ident(trimmed, 0) == Some("return")
        && let expr = &trimmed[1..]
        && !expr
            .iter()
            .any(|t| t.is_punct(b';') || t.is_ident("return"))
        && let Some(h) = try_make_path_helper(param_toks, expr, ctx)
    {
        ctx.bind(name.to_string(), Binding::PathHelper(h));
        return true;
    }
    let pnames = extract_param_names(param_toks);
    let detected = try_detect_fetch_wrapper(&pnames, body, ctx);
    if !detected.is_empty() {
        let wrappers = detected
            .into_iter()
            .map(|(off, w)| {
                ctx.suppressed_call_offsets.insert(off);
                w
            })
            .collect();
        ctx.bind(name.to_string(), Binding::FetchWrapper(wrappers));
    }
    bind_fetcher_params_into_pending(param_toks, ctx);
    false
}

pub(crate) fn skip_type_ann(toks: &[WebTok], pos: usize) -> usize {
    if tok_punct(toks, pos, b':') {
        find_top_level_stop(toks, pos + 1, b"=;", true)
    } else {
        pos
    }
}

fn process_var_decl(
    toks: &[WebTok],
    i: usize,
    ctx: &mut Context,
    out: &mut ScanOut<'_>,
) -> Option<usize> {
    if tok_punct(toks, i + 1, b'{') {
        let close = matching_delim(toks, i + 1, b'{', b'}')?;
        let after = skip_type_ann(toks, close + 1);
        let eq = tok_punct(toks, after, b'=').then_some(after)?;
        let rhs_end = find_top_level_stop(toks, eq + 1, b";", false);
        let rhs = &toks[eq + 1..rhs_end];
        if rhs.len() == 1
            && tok_ident(rhs, 0)
                .is_some_and(|id| matches!(ctx.lookup(id), Some(Binding::FetcherVar)))
        {
            for item in split_top_level(&toks[i + 2..close], b',', true) {
                if let Some(orig) = tok_ident(item, 0)
                    && let Some(m) = as_fetcher_method(orig)
                {
                    let local = tok_punct(item, 1, b':')
                        .then(|| tok_ident(item, 2))
                        .flatten()
                        .unwrap_or(orig);
                    ctx.bind(local.to_string(), Binding::FetcherMethod(m));
                }
            }
            return Some(rhs_end);
        }
        return None;
    }
    let name = tok_ident(toks, i + 1)?;
    let k = skip_type_ann(toks, i + 2);
    if !tok_punct(toks, k, b'=') {
        return None;
    }
    let stmt_end = find_top_level_stop(toks, k + 1, b";,", false);
    let rhs = &toks[k + 1..stmt_end];
    if tok_ident(rhs, 0) == Some("createFetcher") && call_open_after_callee(rhs, 0).is_some() {
        ctx.bind(name.to_string(), Binding::FetcherVar);
        return Some(stmt_end);
    }
    if let Some((params, body, is_block)) = parse_arrow_fn(rhs) {
        if is_block {
            return register_block_fn(name, &params, body, ctx).then_some(stmt_end);
        }
        if let Some(helper) = try_make_path_helper(&params, body, ctx) {
            ctx.bind(name.to_string(), Binding::PathHelper(helper));
            return Some(stmt_end);
        }
        bind_fetcher_params_into_pending(&params, ctx);
        ctx.push_scope();
        scan_tokens(body, ctx, out);
        ctx.pop_scope();
        return Some(stmt_end);
    }
    let vals = eval_expr(rhs, ctx, &BTreeMap::new(), 0);
    let b = if vals.is_empty() {
        Binding::InitOptions(eval_init_spec(rhs, ctx, 0))
    } else {
        Binding::Value(vals)
    };
    ctx.bind(name.to_string(), b);
    None
}

fn try_process_fn_decl(toks: &[WebTok], mut k: usize, ctx: &mut Context) -> Option<usize> {
    if tok_ident(toks, k) == Some("export") {
        k += usize::from(tok_ident(toks, k + 1) == Some("default")) + 1;
    }
    k += usize::from(tok_ident(toks, k) == Some("async"));
    if tok_ident(toks, k) != Some("function") {
        return None;
    }
    let fn_name = tok_ident(toks, k + 1)?;
    let mut p = k + 2;
    if tok_punct(toks, p, b'<')
        && let Some(gt) = matching_angle_close(toks, p)
    {
        p = gt + 1;
    }
    let paren_close = matching_delim(toks, p, b'(', b')')?;
    let b = find_fn_body_brace(toks, paren_close + 1)?;
    let body_close = matching_delim(toks, b, b'{', b'}')?;
    register_block_fn(
        fn_name,
        &toks[p + 1..paren_close],
        &toks[b + 1..body_close],
        ctx,
    );
    Some(b)
}

pub(crate) fn find_fn_body_brace(toks: &[WebTok], mut b: usize) -> Option<usize> {
    let (mut d, mut saw_colon) = (Delims::default(), false);
    while b < toks.len() {
        let t = &toks[b];
        if !matches!(t.kind, WebTokKind::Arrow) && d.is_top(true) {
            if t.is_punct(b';') {
                return None;
            }
            if t.is_punct(b':') {
                saw_colon = true;
            } else if t.is_punct(b'{') {
                if saw_colon
                    && let Some(x) = matching_delim(toks, b, b'{', b'}')
                    && (tok_punct(toks, x + 1, b'{')
                        || tok_punct(toks, x + 1, b'>')
                        || tok_ident(toks, b + 1) == Some("readonly"))
                {
                    (b, saw_colon) = (x + 1, false);
                    continue;
                }
                return Some(b);
            }
        }
        d.step(t, true);
        b += 1;
    }
    None
}

fn bind_fetcher_params_into_pending(param_toks: &[WebTok], ctx: &mut Context) {
    for param in split_top_level(param_toks, b',', true) {
        if let Some(name) = tok_ident(param, 0)
            && let Some(colon) = param.iter().position(|t| t.is_punct(b':'))
            && let ty = &param[colon + 1..]
            && (tok_ident(ty, 0) == Some("Fetcher")
                || (tok_ident(ty, 0) == Some("ReturnType")
                    && tok_punct(ty, 1, b'<')
                    && tok_ident(ty, 2) == Some("typeof")
                    && tok_ident(ty, 3) == Some("createFetcher")))
        {
            ctx.pending_fetcher_params.push(name.to_string());
        }
    }
}

pub(crate) fn find_arrow_after_params(toks: &[WebTok], mut a: usize) -> Option<usize> {
    while a < toks.len() && !matches!(toks[a].kind, WebTokKind::Arrow) {
        if toks[a].is_punct(b';') || toks[a].is_punct(b'=') {
            return None;
        }
        a += 1;
    }
    (a < toks.len()).then_some(a)
}

fn as_fetcher_method(name: &str) -> Option<FetcherMethod> {
    Some(match name {
        "get" => FetcherMethod::Get,
        "post" => FetcherMethod::Post,
        "call" => FetcherMethod::Call,
        "raw" => FetcherMethod::Raw,
        _ => return None,
    })
}

fn parse_arrow_fn(toks: &[WebTok]) -> Option<(Vec<WebTok>, &[WebTok], bool)> {
    let k = usize::from(tok_ident(toks, 0) == Some("async"));
    let (params, arrow_idx) = if tok_punct(toks, k, b'(') {
        let close = matching_delim(toks, k, b'(', b')')?;
        (
            toks[k + 1..close].to_vec(),
            find_arrow_after_params(toks, close + 1)?,
        )
    } else if let Some(s) = tok_ident(toks, k)
        && matches!(toks.get(k + 1).map(|t| &t.kind), Some(WebTokKind::Arrow))
    {
        (
            vec![WebTok {
                offset: toks[k].offset,
                kind: WebTokKind::Ident(s.into()),
            }],
            k + 1,
        )
    } else {
        return None;
    };
    let rest = &toks[arrow_idx + 1..];
    let body = &rest[..find_top_level_stop(rest, 0, b";", false)];
    if let Some(c) = matching_delim(body, 0, b'{', b'}') {
        return Some((params, &body[1..c], true));
    }
    Some((params, body, false))
}

fn try_make_path_helper(
    param_toks: &[WebTok],
    body: &[WebTok],
    ctx: &Context,
) -> Option<PathHelper> {
    if body.iter().any(|t| t.is_ident("fetch")) {
        return None;
    }
    let params = extract_param_names(param_toks);
    let pv = ArgBinding::Provided(vec![Val::Text("{param}".into())]);
    let b: BTreeMap<_, _> = params.iter().map(|p| (p.clone(), pv.clone())).collect();
    (!params.is_empty()
        && eval_expr(body, ctx, &b, 0)
            .iter()
            .any(|v| matches!(v, Val::Text(s) if s.starts_with('/') || s.contains("/api"))))
    .then(|| PathHelper {
        params,
        body: body.to_vec(),
    })
}

fn try_detect_fetch_wrapper(
    params: &[String],
    body: &[WebTok],
    ctx: &Context,
) -> Vec<(usize, FetchWrapper)> {
    let mut out = Vec::new();
    for (i, tok) in body.iter().enumerate() {
        let (args, fixed, needs_api) = if let Some((fm, args)) = lookup_fetcher_call(body, i, ctx) {
            let m = match fm {
                FetcherMethod::Get => "GET",
                FetcherMethod::Post => "POST",
                FetcherMethod::Call | FetcherMethod::Raw => continue,
            };
            (args, Some(m), true)
        } else if tok_ident(body, i) == Some("fetch")
            && !is_prop_access(body, i)
            && let Some(args) = call_args(body, i)
        {
            (args, None, false)
        } else {
            continue;
        };
        let Some(url_arg) = args.first() else {
            continue;
        };
        for (p_idx, p_name) in params.iter().enumerate() {
            if ORIGIN_NAMES.contains(&p_name.as_str()) {
                continue;
            }
            let b = BTreeMap::from([(
                p_name.clone(),
                ArgBinding::Provided(vec![Val::Text("__PATH_ARG__".into())]),
            )]);
            let Some(url_prefix) =
                eval_expr(url_arg, ctx, &b, 0)
                    .into_iter()
                    .find_map(|v| match v {
                        Val::Text(s) => s
                            .split_once("__PATH_ARG__")
                            .filter(|(_, r)| r.is_empty() || r.starts_with('?'))
                            .map(|(p, _)| p.to_string()),
                        _ => None,
                    })
            else {
                continue;
            };
            let (init_param_idx, default_method) = match fixed {
                Some(m) => (None, Some(m.to_string())),
                None => args.get(1).map_or((None, Some("GET".into())), |ia| {
                    inspect_wrapper_init(ia, params, ctx)
                }),
            };
            out.push((
                tok.offset,
                FetchWrapper {
                    path_param_idx: p_idx,
                    init_param_idx,
                    url_prefix,
                    default_method,
                    needs_api_prefix: needs_api,
                },
            ));
            break;
        }
    }
    out
}

fn call_args(toks: &[WebTok], callee_idx: usize) -> Option<Vec<&[WebTok]>> {
    let open = call_open_after_callee(toks, callee_idx)?;
    let close = matching_delim(toks, open, b'(', b')')?;
    Some(split_top_level(&toks[open + 1..close], b',', false))
}

fn lookup_fetcher_call<'a>(
    toks: &'a [WebTok],
    i: usize,
    ctx: &Context,
) -> Option<(FetcherMethod, Vec<&'a [WebTok]>)> {
    if let Some(recv) = tok_ident(toks, i)
        && matches!(ctx.lookup(recv), Some(Binding::FetcherVar))
        && is_member_dot(toks, i + 1)
        && let Some(fm) = tok_ident(toks, i + 2).and_then(as_fetcher_method)
        && let Some(args) = call_args(toks, i + 2)
    {
        return Some((fm, args));
    }
    let name = tok_ident(toks, i).filter(|_| !is_prop_access(toks, i))?;
    if let Some(Binding::FetcherMethod(fm)) = ctx.lookup(name) {
        return call_args(toks, i).map(|args| (*fm, args));
    }
    None
}

fn eval_obj_init(
    toks: &[WebTok],
    params: &[String],
    ctx: &Context,
    depth: usize,
) -> (Option<usize>, InitSpec) {
    let Some(close) = matching_delim(toks, 0, b'{', b'}').filter(|&c| c + 1 == toks.len()) else {
        return (None, InitSpec::Unknown);
    };
    let (mut spread_idx, mut state) = (None, InitSpec::NoMethod);
    for f in split_top_level(&toks[1..close], b',', false) {
        if tok_punct(f, 0, b'.') && tok_punct(f, 1, b'.') && tok_punct(f, 2, b'.') {
            if let Some(idx) = tok_ident(f, 3)
                .filter(|_| f.len() == 4)
                .and_then(|id| params.iter().position(|p| p == id))
            {
                if spread_idx.is_some_and(|prev| prev != idx) {
                    state = InitSpec::Unknown;
                }
                spread_idx = Some(idx);
            } else if let s @ (InitSpec::Methods(_) | InitSpec::Unknown) =
                eval_init_spec(&f[3..], ctx, depth + 1)
            {
                state = s;
            }
        } else if tok_ident(f, 0) == Some("method") {
            state = if tok_punct(f, 1, b':') {
                eval_methods(&f[2..], ctx).map_or(InitSpec::Unknown, InitSpec::Methods)
            } else {
                InitSpec::Unknown
            };
        }
    }
    (spread_idx, state)
}

fn eval_init_spec(expr: &[WebTok], ctx: &Context, depth: usize) -> InitSpec {
    let toks = if depth <= 8 {
        strip_outer_parens_and_ts(expr)
    } else {
        &[]
    };
    if toks.is_empty() {
        return InitSpec::Unknown;
    }
    if let Some((q, c)) = find_top_level_ternary(toks) {
        return match (
            eval_init_spec(&toks[q + 1..c], ctx, depth + 1),
            eval_init_spec(&toks[c + 1..], ctx, depth + 1),
        ) {
            (InitSpec::NoMethod, InitSpec::NoMethod) => InitSpec::NoMethod,
            (InitSpec::Methods(a), InitSpec::Methods(b)) => InitSpec::Methods(
                a.into_iter()
                    .chain(b)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            ),
            _ => InitSpec::Unknown,
        };
    }
    if toks.len() == 1
        && let Some(id) = tok_ident(toks, 0)
    {
        return if id == "undefined" {
            InitSpec::NoMethod
        } else if let Some(Binding::InitOptions(s)) = ctx.lookup(id) {
            s.clone()
        } else {
            InitSpec::Unknown
        };
    }
    eval_obj_init(toks, &[], ctx, depth).1
}

fn inspect_wrapper_init(
    init_arg: &[WebTok],
    params: &[String],
    ctx: &Context,
) -> (Option<usize>, Option<String>) {
    if init_arg.len() == 1
        && let Some(idx) = tok_ident(init_arg, 0).and_then(|id| params.iter().position(|p| p == id))
    {
        return (Some(idx), Some("GET".into()));
    }
    let (spread_idx, obj_spec) = eval_obj_init(init_arg, params, ctx, 0);
    let chosen = if spread_idx.is_some() {
        obj_spec
    } else {
        eval_init_spec(init_arg, ctx, 0)
    };
    let def = match chosen {
        InitSpec::NoMethod => Some("GET".into()),
        InitSpec::Methods(ms) if ms.len() == 1 => Some(ms[0].clone()),
        _ => None,
    };
    (spread_idx, def)
}

fn try_extract_call_at(toks: &[WebTok], i: usize, ctx: &Context, out: &mut ScanOut<'_>) {
    let off = toks[i].offset;
    if ctx.scopes.iter().any(|s| s.1) || ctx.suppressed_call_offsets.contains(&off) {
        return;
    }
    if tok_ident(toks, i) == Some("new")
        && !is_prop_access(toks, i)
        && tok_ident(toks, i + 1) == Some("EventSource")
        && let Some(args) = call_args(toks, i + 1)
        && let Some(url_arg) = args.first()
    {
        out.emit_pairs(
            &["GET".to_string()],
            &eval_normalized_paths(url_arg, "", false, ctx),
            off,
        );
        return;
    }
    if let Some((fm, args)) = lookup_fetcher_call(toks, i, ctx) {
        let (ms, p_arg) = match fm {
            FetcherMethod::Get => (Some(vec!["GET".into()]), args.first()),
            FetcherMethod::Post => (Some(vec!["POST".into()]), args.first()),
            FetcherMethod::Call | FetcherMethod::Raw => {
                (args.first().and_then(|m| eval_methods(m, ctx)), args.get(1))
            }
        };
        if let (Some(ms), Some(p)) = (ms, p_arg) {
            out.emit_pairs(&ms, &eval_normalized_paths(p, "", true, ctx), off);
        }
        return;
    }
    let Some(name) = tok_ident(toks, i).filter(|_| !is_prop_access(toks, i)) else {
        return;
    };
    let Some(args) = call_args(toks, i) else {
        return;
    };
    let emit_w = |out: &mut ScanOut<'_>, w: &FetchWrapper| {
        let Some(pa) = args.get(w.path_param_idx) else {
            return;
        };
        let def = w.default_method.as_deref();
        let ms = match w.init_param_idx.and_then(|idx| args.get(idx)) {
            None => def.map(|d| vec![d.to_string()]),
            Some(ia) => match eval_init_spec(ia, ctx, 0) {
                InitSpec::NoMethod => def.map(|d| vec![d.into()]),
                InitSpec::Methods(ms) => Some(ms),
                InitSpec::Unknown => None,
            },
        };
        if let Some(ms) = ms {
            let paths = eval_normalized_paths(pa, &w.url_prefix, w.needs_api_prefix, ctx);
            out.emit_pairs(&ms, &paths, off);
        }
    };
    match ctx.lookup(name) {
        Some(Binding::FetchWrapper(ws)) => ws.iter().for_each(|w| emit_w(out, w)),
        _ if name == "fetch" => emit_w(
            out,
            &FetchWrapper {
                path_param_idx: 0,
                init_param_idx: Some(1),
                url_prefix: String::new(),
                default_method: Some("GET".into()),
                needs_api_prefix: false,
            },
        ),
        _ => {}
    }
}

fn eval_normalized_paths(
    expr: &[WebTok],
    prefix: &str,
    ensure_api: bool,
    ctx: &Context,
) -> Vec<String> {
    let is_ext = |r: &str| {
        ["http://", "https://", "ws://", "wss://", "//"]
            .iter()
            .any(|p| r.trim().starts_with(p))
    };
    let mut out = BTreeSet::new();
    for v in eval_expr(expr, ctx, &BTreeMap::new(), 0) {
        let raw = match v {
            Val::Text(s) if !is_ext(&s) && ensure_api && !s.starts_with("/api/") && s != "/api" => {
                format!("/api/{}", s.strip_prefix('/').unwrap_or(&s))
            }
            Val::Text(s) if !is_ext(&s) => format!("{prefix}{s}"),
            Val::QueryOnly if !ensure_api && !prefix.is_empty() => prefix.to_string(),
            _ => continue,
        };
        if !is_ext(&raw)
            && let Some(norm) = normalize_api_path(&raw)
        {
            out.insert(norm);
        }
    }
    out.into_iter().collect()
}

fn eval_methods(expr: &[WebTok], ctx: &Context) -> Option<Vec<String>> {
    const ALLOWED: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
    let methods: BTreeSet<String> = eval_expr(expr, ctx, &BTreeMap::new(), 0)
        .into_iter()
        .filter_map(|v| match v {
            Val::Text(s) => {
                Some(s.trim().to_ascii_uppercase()).filter(|u| ALLOWED.contains(&u.as_str()))
            }
            _ => None,
        })
        .collect();
    (!methods.is_empty()).then(|| methods.into_iter().collect())
}

fn eval_expr(
    toks: &[WebTok],
    ctx: &Context,
    bindings: &BTreeMap<String, ArgBinding>,
    depth: usize,
) -> Vec<Val> {
    if toks.is_empty() || depth > 12 {
        return Vec::new();
    }
    let toks = strip_outer_parens_and_ts(toks);
    if toks.is_empty() {
        return Vec::new();
    }
    if let Some((q_idx, colon_idx)) = find_top_level_ternary(toks) {
        let c = strip_outer_parens_and_ts(&toks[..q_idx]);
        let (t_br, f_br) = (&toks[q_idx + 1..colon_idx], &toks[colon_idx + 1..]);
        if let Some(b) = (c.len() == 1)
            .then(|| tok_ident(c, 0).and_then(|id| bindings.get(id)))
            .flatten()
        {
            let br = if matches!(b, ArgBinding::Omitted) {
                f_br
            } else {
                t_br
            };
            return eval_expr(br, ctx, bindings, depth + 1);
        }
        let mut out = eval_expr(t_br, ctx, bindings, depth + 1);
        out.extend(eval_expr(f_br, ctx, bindings, depth + 1));
        return collapse_query_if_only(out);
    }
    let plus_parts = split_top_level(toks, b'+', false);
    if plus_parts.len() > 1 {
        let evals: Vec<_> = plus_parts
            .iter()
            .map(|p| eval_expr(p, ctx, bindings, depth + 1))
            .collect();
        if !evals
            .iter()
            .any(|vs| vs.iter().any(|v| !matches!(v, Val::QueryOnly)))
        {
            return Vec::new();
        }
        let mut acc = Vec::new();
        for (idx, vals) in evals.into_iter().enumerate() {
            let c = if vals.is_empty() {
                subst_unknown(&acc)
            } else {
                vals
            };
            acc = if idx == 0 {
                c
            } else {
                concat_val_sets(&acc, &c)
            };
        }
        return acc;
    }
    if toks.len() == 1 {
        return match &toks[0].kind {
            WebTokKind::Str(s) => vec![if s.starts_with('?') {
                Val::QueryOnly
            } else {
                Val::Text(s.clone())
            }],
            WebTokKind::Template(parts) => eval_template(parts, ctx, bindings, depth + 1),
            WebTokKind::Ident(id) => match bindings.get(id) {
                Some(ArgBinding::Omitted) => vec![Val::Text(String::new())],
                Some(ArgBinding::Provided(v)) => v.clone(),
                None => match ctx.lookup(id) {
                    Some(Binding::Value(v)) => v.clone(),
                    _ if ORIGIN_NAMES.contains(&id.as_str()) => vec![Val::Origin],
                    _ => Vec::new(),
                },
            },
            _ => Vec::new(),
        };
    }
    if tok_ident(toks, 0) == Some("new") && tok_ident(toks, 1) == Some("URLSearchParams") {
        return vec![Val::QueryOnly];
    }
    if let Some(callee) = tok_ident(toks, 0)
        && let Some(open) = call_open_after_callee(toks, 0)
        && let Some(close) = matching_delim(toks, open, b'(', b')')
        && close + 1 == toks.len()
    {
        if matches!(callee, "qs" | "queryString" | "locatorQs") {
            return vec![Val::QueryOnly];
        }
        if let Some(Binding::PathHelper(helper)) = ctx.lookup(callee) {
            let args = split_top_level(&toks[open + 1..close], b',', false);
            let mut sub = BTreeMap::new();
            for (idx, p) in helper.params.iter().enumerate() {
                let b = args.get(idx).map_or(ArgBinding::Omitted, |at| {
                    let ev = eval_expr(at, ctx, bindings, depth + 1);
                    ArgBinding::Provided(if ev.is_empty() {
                        vec![Val::Text("{param}".into())]
                    } else {
                        ev
                    })
                });
                sub.insert(p.clone(), b);
            }
            return eval_expr(&helper.body, ctx, &sub, depth + 1);
        }
    }
    Vec::new()
}

fn push_uniq(out: &mut Vec<Val>, v: Val) {
    if !out.contains(&v) {
        out.push(v);
    }
}

fn subst_unknown(acc: &[Val]) -> Vec<Val> {
    let has_q = acc
        .iter()
        .any(|v| matches!(v, Val::QueryOnly) || matches!(v, Val::Text(s) if s.contains('?')));
    vec![if has_q {
        Val::QueryOnly
    } else {
        Val::Text("{param}".into())
    }]
}

fn eval_template(
    parts: &[TemplatePart],
    ctx: &Context,
    bindings: &BTreeMap<String, ArgBinding>,
    depth: usize,
) -> Vec<Val> {
    if depth > 12 {
        return Vec::new();
    }
    let mut acc = vec![Val::Text(String::new())];
    for part in parts {
        let rhs = match part {
            TemplatePart::Text(s) => vec![Val::Text(s.clone())],
            TemplatePart::Expr(expr) => match eval_expr(expr, ctx, bindings, depth + 1) {
                ev if ev.is_empty() => subst_unknown(&acc),
                ev => ev,
            },
        };
        acc = concat_val_sets(&acc, &rhs);
    }
    acc.into_iter()
        .map(|v| match v {
            Val::Text(s) if s.starts_with('?') => Val::QueryOnly,
            other => other,
        })
        .collect()
}

fn concat_val_sets(lhs: &[Val], rhs: &[Val]) -> Vec<Val> {
    let mut out = Vec::new();
    for a in lhs {
        for b in rhs {
            let v = match (a, b) {
                (Val::Origin, Val::Origin) => Val::Origin,
                (Val::Origin, Val::Text(t)) => Val::Text(t.clone()),
                (Val::Text(s), Val::QueryOnly) if !s.is_empty() => Val::Text(s.clone()),
                (Val::Origin | Val::Text(_), Val::QueryOnly) | (Val::QueryOnly, _) => {
                    Val::QueryOnly
                }
                (Val::Text(s), Val::Origin) => Val::Text(format!("{s}{{param}}")),
                (Val::Text(x), Val::Text(y)) => Val::Text(if x.contains('?') {
                    x.clone()
                } else {
                    format!("{x}{y}")
                }),
            };
            push_uniq(&mut out, v);
        }
    }
    out
}

fn collapse_query_if_only(vals: Vec<Val>) -> Vec<Val> {
    let is_q_or_empty =
        |v: &Val| matches!(v, Val::QueryOnly) || matches!(v, Val::Text(s) if s.is_empty());
    if vals.iter().any(|v| matches!(v, Val::QueryOnly)) && vals.iter().all(is_q_or_empty) {
        return vec![Val::QueryOnly];
    }
    let mut out = Vec::new();
    vals.into_iter().for_each(|v| push_uniq(&mut out, v));
    out
}

pub(crate) fn strip_outer_parens_and_ts(mut toks: &[WebTok]) -> &[WebTok] {
    loop {
        if toks.len() >= 2 && matching_delim(toks, 0, b'(', b')') == Some(toks.len() - 1) {
            toks = &toks[1..toks.len() - 1];
            continue;
        }
        if toks.last().is_some_and(|t| t.is_punct(b'!')) {
            toks = &toks[..toks.len() - 1];
            continue;
        }
        let mut d = Delims::default();
        if let Some(cut) = toks.iter().enumerate().find_map(|(idx, t)| {
            let hit = d.is_top(false) && idx > 0 && (t.is_ident("as") || t.is_ident("satisfies"));
            d.step(t, false);
            hit.then_some(idx)
        }) {
            toks = &toks[..cut];
            continue;
        }
        break;
    }
    toks
}

pub(crate) fn find_top_level_ternary(toks: &[WebTok]) -> Option<(usize, usize)> {
    let (mut d, mut q_idx, mut nested_q) = (Delims::default(), None, 0usize);
    for (idx, t) in toks.iter().enumerate() {
        if d.is_top(false) {
            if t.is_punct(b'?') {
                if q_idx.is_none() {
                    q_idx = Some(idx);
                } else {
                    nested_q += 1;
                }
            } else if t.is_punct(b':') && q_idx.is_some() {
                if nested_q == 0 {
                    return Some((q_idx?, idx));
                }
                nested_q -= 1;
            }
        }
        d.step(t, false);
    }
    None
}

pub(crate) fn call_open_after_callee(toks: &[WebTok], idx: usize) -> Option<usize> {
    match toks.get(idx + 1).map(|t| &t.kind) {
        Some(WebTokKind::Punct(b'(')) => Some(idx + 1),
        Some(WebTokKind::OptChain) if tok_punct(toks, idx + 2, b'(') => Some(idx + 2),
        Some(WebTokKind::Punct(b'<')) => matching_angle_close(toks, idx + 1)
            .filter(|&gt| tok_punct(toks, gt + 1, b'('))
            .map(|gt| gt + 1),
        _ => None,
    }
}

fn matching_angle_close(toks: &[WebTok], open_idx: usize) -> Option<usize> {
    let mut d = Delims {
        angle: 1,
        ..Delims::default()
    };
    for (idx, t) in toks.iter().enumerate().skip(open_idx + 1) {
        if matches!(t.kind, WebTokKind::Arrow) {
            continue;
        }
        if d.is_top(false) && t.is_punct(b'>') && d.angle == 1 {
            return Some(idx);
        }
        if !d.step(t, true) || (d.is_top(false) && t.is_punct(b';')) {
            return None;
        }
    }
    None
}

pub(crate) fn matching_delim(
    toks: &[WebTok],
    open_idx: usize,
    open_ch: u8,
    close_ch: u8,
) -> Option<usize> {
    if !tok_punct(toks, open_idx, open_ch) {
        return None;
    }
    let mut depth = 0usize;
    for (idx, t) in toks.iter().enumerate().skip(open_idx) {
        if t.is_punct(open_ch) {
            depth += 1;
        } else if t.is_punct(close_ch) {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

pub(crate) fn split_top_level(toks: &[WebTok], sep: u8, track_angle: bool) -> Vec<&[WebTok]> {
    let (mut out, mut d, mut start) = (Vec::new(), Delims::default(), 0usize);
    for (idx, t) in toks.iter().enumerate() {
        if d.is_top(track_angle) && t.is_punct(sep) {
            out.push(&toks[start..idx]);
            start = idx + 1;
        }
        d.step(t, track_angle);
    }
    if start < toks.len() {
        out.push(&toks[start..]);
    }
    out
}

pub(crate) fn find_top_level_stop(
    toks: &[WebTok],
    start: usize,
    targets: &[u8],
    track_angle: bool,
) -> usize {
    let mut d = Delims::default();
    for (idx, t) in toks.iter().enumerate().skip(start) {
        if d.is_top(track_angle) && targets.iter().any(|&c| t.is_punct(c)) {
            return idx;
        }
        if !d.step(t, track_angle) {
            return idx;
        }
    }
    toks.len()
}

pub(crate) fn is_member_dot(toks: &[WebTok], idx: usize) -> bool {
    toks.get(idx)
        .is_some_and(|t| matches!(t.kind, WebTokKind::Punct(b'.') | WebTokKind::OptChain))
}

pub(crate) fn is_prop_access(toks: &[WebTok], idx: usize) -> bool {
    idx > 0 && is_member_dot(toks, idx - 1)
}
