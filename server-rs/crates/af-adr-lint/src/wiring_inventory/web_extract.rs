use std::collections::{BTreeMap, BTreeSet};

use super::{ClientHttpCall, normalize_api_path};
use crate::lexer::{Language, LexedFile, lex_source};
use crate::repo_guards::ts_tok::decode_quoted_escapes;

#[derive(Debug, Clone)]
enum WebTokKind {
    Ident(String),
    Str(String),
    Template(Vec<TemplatePart>),
    Num,
    Regex,
    OptChain,
    Arrow,
    Punct(u8),
}

#[derive(Debug, Clone)]
enum TemplatePart {
    Text(String),
    Expr(Vec<WebTok>),
}

#[derive(Debug, Clone)]
struct WebTok {
    offset: usize,
    kind: WebTokKind,
}

impl WebTok {
    fn new(offset: usize, kind: WebTokKind) -> Self {
        Self { offset, kind }
    }
}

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
}

#[derive(Debug, Clone)]
enum Binding {
    FetcherVar,
    FetcherMethod(FetcherMethod),
    Value(Vec<Val>),
    PathHelper(PathHelper),
    FetchWrapper(FetchWrapper),
}

#[derive(Default)]
struct Delims {
    paren: usize,
    bracket: usize,
    brace: usize,
    angle: usize,
}

impl Delims {
    fn is_top(&self, track_angle: bool) -> bool {
        self.paren == 0 && self.bracket == 0 && self.brace == 0 && (!track_angle || self.angle == 0)
    }

    fn step(&mut self, t: &WebTok, track_angle: bool) -> bool {
        match t.kind {
            WebTokKind::Punct(b'(') => self.paren += 1,
            WebTokKind::Punct(b')') => {
                if self.paren == 0 {
                    return false;
                }
                self.paren -= 1;
            }
            WebTokKind::Punct(b'[') => self.bracket += 1,
            WebTokKind::Punct(b']') => self.bracket = self.bracket.saturating_sub(1),
            WebTokKind::Punct(b'{') => self.brace += 1,
            WebTokKind::Punct(b'}') => {
                if self.brace == 0 {
                    return false;
                }
                self.brace -= 1;
            }
            WebTokKind::Punct(b'<') if track_angle => self.angle += 1,
            WebTokKind::Punct(b'>') if track_angle => self.angle = self.angle.saturating_sub(1),
            _ => {}
        }
        true
    }
}

struct Scope {
    bindings: BTreeMap<String, Binding>,
    skip_direct_fetch: bool,
}

struct Context {
    scopes: Vec<Scope>,
    pending_fetcher_params: Vec<String>,
    pending_skip_direct_fetch: bool,
}

impl Context {
    fn new() -> Self {
        Self {
            scopes: vec![Scope {
                bindings: BTreeMap::new(),
                skip_direct_fetch: false,
            }],
            pending_fetcher_params: Vec::new(),
            pending_skip_direct_fetch: false,
        }
    }

    fn push_scope(&mut self) {
        let mut bindings = BTreeMap::new();
        for name in self.pending_fetcher_params.drain(..) {
            bindings.insert(name, Binding::FetcherVar);
        }
        self.scopes.push(Scope {
            bindings,
            skip_direct_fetch: std::mem::take(&mut self.pending_skip_direct_fetch),
        });
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn bind(&mut self, name: String, b: Binding) {
        self.scopes
            .last_mut()
            .expect("root scope")
            .bindings
            .insert(name, b);
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|s| s.bindings.get(name))
    }

    fn in_skip_direct_fetch(&self) -> bool {
        self.scopes.iter().any(|s| s.skip_direct_fetch)
    }
}

pub fn extract_web_calls(src: &str, rel_path: &str) -> Result<Vec<ClientHttpCall>, String> {
    let is_jsx = rel_path.ends_with(".tsx") || rel_path.ends_with(".jsx");
    let lex = lex_source(Language::TsJs { is_jsx }, src);
    let toks = tokenize_bytes(lex.code_only.as_bytes(), 0);
    let mut ctx = Context::new();
    let mut calls = Vec::new();
    scan_tokens(&toks, &lex, rel_path, &mut ctx, &mut calls);
    Ok(calls)
}

fn tokenize_bytes(bytes: &[u8], base_offset: usize) -> Vec<WebTok> {
    let (mut out, mut i) = (Vec::new(), 0usize);
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let offset = base_offset + i;
        if b == b'"' || b == b'\'' {
            let (s, next) = scan_quoted(bytes, i, b);
            out.push(WebTok::new(offset, WebTokKind::Str(s)));
            i = next;
        } else if b == b'`' {
            let (parts, next) = scan_template(bytes, i + 1, base_offset);
            out.push(WebTok::new(offset, WebTokKind::Template(parts)));
            i = next;
        } else if b == b'/'
            && can_start_regex(out.last())
            && let Some(next) = scan_regex_end(bytes, i)
        {
            out.push(WebTok::new(offset, WebTokKind::Regex));
            i = next;
        } else if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            let s = String::from_utf8_lossy(&bytes[start..i]).into_owned();
            out.push(WebTok::new(offset, WebTokKind::Ident(s)));
        } else if b.is_ascii_digit() {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(WebTok::new(offset, WebTokKind::Num));
        } else if b == b'?'
            && bytes.get(i + 1) == Some(&b'.')
            && !bytes.get(i + 2).is_some_and(u8::is_ascii_digit)
        {
            out.push(WebTok::new(offset, WebTokKind::OptChain));
            i += 2;
        } else if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
            out.push(WebTok::new(offset, WebTokKind::Arrow));
            i += 2;
        } else {
            out.push(WebTok::new(offset, WebTokKind::Punct(b)));
            i += 1;
        }
    }
    out
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> (String, usize) {
    let (mut i, mut raw) = (start + 1, Vec::new());
    while i < bytes.len() {
        let cur = bytes[i];
        if cur == b'\\' {
            raw.push(cur);
            if let Some(&esc) = bytes.get(i + 1) {
                raw.push(esc);
                i += 2;
            } else {
                i += 1;
            }
        } else if cur == quote {
            i += 1;
            break;
        } else {
            raw.push(cur);
            i += 1;
        }
    }
    (
        decode_quoted_escapes(&String::from_utf8_lossy(&raw), false),
        i,
    )
}

fn scan_template(bytes: &[u8], mut i: usize, base_offset: usize) -> (Vec<TemplatePart>, usize) {
    let (mut parts, mut text) = (Vec::new(), Vec::new());
    while i < bytes.len() {
        let cur = bytes[i];
        if cur == b'\\' {
            text.push(cur);
            if let Some(&esc) = bytes.get(i + 1) {
                text.push(esc);
                i += 2;
            } else {
                i += 1;
            }
        } else if cur == b'$' && bytes.get(i + 1) == Some(&b'{') {
            if !text.is_empty() {
                parts.push(TemplatePart::Text(decode_quoted_escapes(
                    &String::from_utf8_lossy(&text),
                    false,
                )));
                text.clear();
            }
            let expr_start = i + 2;
            let expr_end = find_template_expr_end(bytes, expr_start);
            parts.push(TemplatePart::Expr(tokenize_bytes(
                &bytes[expr_start..expr_end],
                base_offset + expr_start,
            )));
            i = (expr_end + 1).min(bytes.len());
        } else if cur == b'`' {
            i += 1;
            break;
        } else {
            text.push(cur);
            i += 1;
        }
    }
    if !text.is_empty() {
        parts.push(TemplatePart::Text(decode_quoted_escapes(
            &String::from_utf8_lossy(&text),
            false,
        )));
    }
    (parts, i)
}

fn find_template_expr_end(bytes: &[u8], mut i: usize) -> usize {
    let mut depth = 1usize;
    while i < bytes.len() {
        let cur = bytes[i];
        if cur == b'"' || cur == b'\'' {
            i = scan_quoted(bytes, i, cur).1;
            continue;
        }
        if cur == b'`' {
            i = scan_template(bytes, i + 1, 0).1;
            continue;
        }
        if cur == b'{' {
            depth += 1;
        } else if cur == b'}' {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    bytes.len()
}

fn can_start_regex(prev: Option<&WebTok>) -> bool {
    let Some(t) = prev else { return true };
    match &t.kind {
        WebTokKind::Arrow | WebTokKind::Regex => true,
        WebTokKind::Punct(p) => !matches!(p, b')' | b']' | b'}' | b'>'),
        WebTokKind::Ident(s) => matches!(
            s.as_str(),
            "return"
                | "throw"
                | "case"
                | "default"
                | "typeof"
                | "void"
                | "delete"
                | "await"
                | "yield"
                | "in"
                | "instanceof"
                | "new"
                | "else"
        ),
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

fn scan_tokens(
    toks: &[WebTok],
    lex: &LexedFile,
    rel_path: &str,
    ctx: &mut Context,
    calls: &mut Vec<ClientHttpCall>,
) {
    let mut i = 0usize;
    while i < toks.len() {
        if let Some(next) = try_skip_type_decl(toks, i) {
            i = next;
            continue;
        }
        if matches!(tok_ident(toks, i), Some("const" | "let" | "var"))
            && let Some(step) = process_var_decl(toks, i, ctx)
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
        if tok_punct(toks, i, b'{') {
            ctx.push_scope();
            i += 1;
            continue;
        }
        if tok_punct(toks, i, b'}') {
            ctx.pop_scope();
            i += 1;
            continue;
        }
        if let Some(name) = tok_ident(toks, i)
            && !is_prop_access(toks, i)
            && !is_decl_keyword_before(toks, i)
            && tok_punct(toks, i + 1, b'=')
            && !tok_punct(toks, i + 2, b'=')
            && !matches!(toks.get(i + 2).map(|t| &t.kind), Some(WebTokKind::Arrow))
        {
            let rhs_end = find_decl_end(toks, i + 2, true);
            let vals = match ctx.lookup(name) {
                Some(Binding::Value(_)) => {
                    eval_expr(&toks[i + 2..rhs_end], ctx, &BTreeMap::new(), 0)
                }
                _ => Vec::new(),
            };
            ctx.bind(name.to_string(), Binding::Value(vals));
        }
        try_extract_call_at(toks, i, lex, rel_path, ctx, calls);
        i += 1;
    }
}

fn try_skip_type_decl(toks: &[WebTok], i: usize) -> Option<usize> {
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
        while j < toks.len() && !tok_punct(toks, j, b'{') {
            j += 1;
        }
        return matching_delim(toks, j, b'{', b'}').map(|c| c + 1);
    }
    if id == "type" && tok_punct(toks, j, b'=') {
        return Some(
            find_decl_end(toks, j + 1, false)
                .saturating_add(1)
                .min(toks.len()),
        );
    }
    None
}

fn process_var_decl(toks: &[WebTok], i: usize, ctx: &mut Context) -> Option<usize> {
    if tok_punct(toks, i + 1, b'{') {
        let close = matching_delim(toks, i + 1, b'{', b'}')?;
        let eq = find_assign_after_pattern(toks, close + 1)?;
        let rhs_end = find_decl_end(toks, eq + 1, false);
        let rhs = &toks[eq + 1..rhs_end];
        if rhs.len() == 1
            && let Some(rhs_id) = tok_ident(rhs, 0)
            && matches!(ctx.lookup(rhs_id), Some(Binding::FetcherVar))
        {
            for item in split_top_level(&toks[i + 2..close], b',', true) {
                let Some(orig) = tok_ident(item, 0) else {
                    continue;
                };
                let method = match orig {
                    "get" => FetcherMethod::Get,
                    "post" => FetcherMethod::Post,
                    "call" => FetcherMethod::Call,
                    "raw" => FetcherMethod::Raw,
                    _ => continue,
                };
                let local = if tok_punct(item, 1, b':') {
                    tok_ident(item, 2).unwrap_or(orig)
                } else {
                    orig
                };
                ctx.bind(local.to_string(), Binding::FetcherMethod(method));
            }
            return Some(rhs_end);
        }
        return None;
    }

    let name = tok_ident(toks, i + 1)?;
    let mut k = i + 2;
    if tok_punct(toks, k, b':') {
        k = find_assign_or_semi(toks, k + 1);
    }
    if !tok_punct(toks, k, b'=') {
        return None;
    }
    let rhs_start = k + 1;
    let stmt_end = find_decl_end(toks, rhs_start, true);
    let rhs = &toks[rhs_start..stmt_end];

    if tok_ident(rhs, 0) == Some("createFetcher") && call_open_after_callee(rhs, 0).is_some() {
        ctx.bind(name.to_string(), Binding::FetcherVar);
        return Some(stmt_end);
    }
    if let Some((params, body)) = parse_arrow_fn(rhs) {
        bind_fetcher_params_into_pending(&params, ctx);
        if let Some(helper) = try_make_path_helper(&params, body, ctx) {
            ctx.bind(name.to_string(), Binding::PathHelper(helper));
            return Some(stmt_end);
        }
        return None;
    }
    let vals = eval_expr(rhs, ctx, &BTreeMap::new(), 0);
    ctx.bind(name.to_string(), Binding::Value(vals));
    None
}

fn try_process_fn_decl(toks: &[WebTok], mut k: usize, ctx: &mut Context) -> Option<usize> {
    if tok_ident(toks, k) == Some("export") {
        k += 1;
        if tok_ident(toks, k) == Some("default") {
            k += 1;
        }
    }
    if tok_ident(toks, k) == Some("async") {
        k += 1;
    }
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
    let param_toks = &toks[p + 1..paren_close];
    let mut b = paren_close + 1;
    while b < toks.len() && !tok_punct(toks, b, b'{') && !tok_punct(toks, b, b';') {
        b += 1;
    }
    let body_close = matching_delim(toks, b, b'{', b'}')?;
    let body = &toks[b + 1..body_close];

    bind_fetcher_params_into_pending(param_toks, ctx);
    let param_names: Vec<String> = split_top_level(param_toks, b',', true)
        .into_iter()
        .filter_map(|par| tok_ident(par, 0).map(str::to_string))
        .collect();

    if fn_name == "createFetcher" {
        ctx.pending_skip_direct_fetch = true;
        return Some(b);
    }
    if let Some(helper_expr) = single_return_expr(body)
        && let Some(helper) = try_make_path_helper(param_toks, helper_expr, ctx)
    {
        ctx.bind(fn_name.to_string(), Binding::PathHelper(helper));
        return Some(b);
    }
    if let Some(wrapper) = try_detect_fetch_wrapper(&param_names, body, ctx) {
        ctx.bind(fn_name.to_string(), Binding::FetchWrapper(wrapper));
        ctx.pending_skip_direct_fetch = true;
    }
    Some(b)
}

fn bind_fetcher_params_into_pending(param_toks: &[WebTok], ctx: &mut Context) {
    for param in split_top_level(param_toks, b',', true) {
        let Some(name) = tok_ident(param, 0) else {
            continue;
        };
        let Some(colon) = param.iter().position(|t| tok_punct_is(t, b':')) else {
            continue;
        };
        let ty = &param[colon + 1..];
        let is_fetcher = tok_ident(ty, 0) == Some("Fetcher")
            || (tok_ident(ty, 0) == Some("ReturnType")
                && tok_punct(ty, 1, b'<')
                && tok_ident(ty, 2) == Some("typeof")
                && tok_ident(ty, 3) == Some("createFetcher"));
        if is_fetcher {
            ctx.pending_fetcher_params.push(name.to_string());
        }
    }
}

fn single_return_expr(mut body: &[WebTok]) -> Option<&[WebTok]> {
    while body.last().is_some_and(|t| tok_punct_is(t, b';')) {
        body = &body[..body.len() - 1];
    }
    (tok_ident(body, 0) == Some("return"))
        .then_some(&body[1..])
        .filter(|e| {
            !e.iter()
                .any(|t| tok_punct_is(t, b';') || tok_ident_is(t, "return"))
        })
}

fn find_arrow_after_params(toks: &[WebTok], mut a: usize) -> Option<usize> {
    while a < toks.len() && !matches!(toks[a].kind, WebTokKind::Arrow) {
        if tok_punct_is(&toks[a], b';') || tok_punct_is(&toks[a], b'=') {
            return None;
        }
        a += 1;
    }
    (a < toks.len()).then_some(a)
}

fn parse_arrow_fn(toks: &[WebTok]) -> Option<(Vec<WebTok>, &[WebTok])> {
    let k = usize::from(tok_ident(toks, 0) == Some("async"));
    let (params, arrow_idx) = if tok_punct(toks, k, b'(') {
        let close = matching_delim(toks, k, b'(', b')')?;
        let a = find_arrow_after_params(toks, close + 1)?;
        (toks[k + 1..close].to_vec(), a)
    } else if let Some(single) = tok_ident(toks, k)
        && matches!(toks.get(k + 1).map(|t| &t.kind), Some(WebTokKind::Arrow))
    {
        (
            vec![WebTok {
                offset: toks[k].offset,
                kind: WebTokKind::Ident(single.to_string()),
            }],
            k + 1,
        )
    } else {
        return None;
    };
    let rest = &toks[arrow_idx + 1..];
    let body_end = find_decl_end(rest, 0, false);
    let body = &rest[..body_end];
    if tok_punct(body, 0, b'{') {
        let close = matching_delim(body, 0, b'{', b'}')?;
        return Some((params, single_return_expr(&body[1..close])?));
    }
    Some((params, body))
}

fn try_make_path_helper(
    param_toks: &[WebTok],
    body: &[WebTok],
    ctx: &Context,
) -> Option<PathHelper> {
    if body.iter().any(|t| tok_ident_is(t, "fetch")) {
        return None;
    }
    let params: Vec<String> = split_top_level(param_toks, b',', true)
        .into_iter()
        .filter_map(|p| tok_ident(p, 0).map(str::to_string))
        .collect();
    if params.is_empty() {
        return None;
    }
    let test_bindings: BTreeMap<_, _> = params
        .iter()
        .map(|p| {
            (
                p.clone(),
                ArgBinding::Provided(vec![Val::Text("{param}".to_string())]),
            )
        })
        .collect();
    let looks_like_path = eval_expr(body, ctx, &test_bindings, 0)
        .iter()
        .any(|v| matches!(v, Val::Text(s) if s.starts_with('/') || s.contains("/api")));
    looks_like_path.then(|| PathHelper {
        params,
        body: body.to_vec(),
    })
}

fn try_detect_fetch_wrapper(
    params: &[String],
    body: &[WebTok],
    ctx: &Context,
) -> Option<FetchWrapper> {
    for (i, tok) in body.iter().enumerate() {
        if !tok_ident_is(tok, "fetch") || is_prop_access(body, i) {
            continue;
        }
        let Some(open) = call_open_after_callee(body, i) else {
            continue;
        };
        let Some(close) = matching_delim(body, open, b'(', b')') else {
            continue;
        };
        let args = split_top_level(&body[open + 1..close], b',', false);
        let url_arg = args.first()?;
        for (p_idx, p_name) in params.iter().enumerate() {
            if matches!(
                p_name.as_str(),
                "origin" | "serverOrigin" | "baseUrl" | "apiOrigin"
            ) {
                continue;
            }
            let mut bindings = BTreeMap::new();
            bindings.insert(
                p_name.clone(),
                ArgBinding::Provided(vec![Val::Text("__PATH_ARG__".to_string())]),
            );
            if let Some(url_prefix) =
                eval_expr(url_arg, ctx, &bindings, 0)
                    .into_iter()
                    .find_map(|v| match v {
                        Val::Text(s) => s.strip_suffix("__PATH_ARG__").map(str::to_string),
                        _ => None,
                    })
            {
                let (init_param_idx, default_method) = match args.get(1) {
                    None => (None, Some("GET".to_string())),
                    Some(init_arg) => inspect_wrapper_init(init_arg, params, ctx),
                };
                return Some(FetchWrapper {
                    path_param_idx: p_idx,
                    init_param_idx,
                    url_prefix,
                    default_method,
                });
            }
        }
    }
    None
}

fn inspect_wrapper_init(
    init_arg: &[WebTok],
    params: &[String],
    ctx: &Context,
) -> (Option<usize>, Option<String>) {
    if init_arg.len() == 1
        && let Some(idx) = tok_ident(init_arg, 0).and_then(|id| params.iter().position(|p| p == id))
    {
        return (Some(idx), Some("GET".to_string()));
    }
    if tok_punct(init_arg, 0, b'{')
        && let Some(close) = matching_delim(init_arg, 0, b'{', b'}')
    {
        let mut init_param_idx = None;
        let mut explicit = None;
        for field in split_top_level(&init_arg[1..close], b',', false) {
            if tok_punct(field, 0, b'.') && tok_punct(field, 1, b'.') && tok_punct(field, 2, b'.') {
                init_param_idx =
                    tok_ident(field, 3).and_then(|id| params.iter().position(|p| p == id));
            } else if tok_ident(field, 0) == Some("method") && tok_punct(field, 1, b':') {
                explicit = eval_methods(&field[2..], ctx, &BTreeMap::new());
            }
        }
        if let Some(ms) = explicit
            && ms.len() == 1
        {
            return (init_param_idx, Some(ms[0].clone()));
        }
        return (init_param_idx, Some("GET".to_string()));
    }
    (None, Some("GET".to_string()))
}

fn try_extract_call_at(
    toks: &[WebTok],
    i: usize,
    lex: &LexedFile,
    rel_path: &str,
    ctx: &Context,
    calls: &mut Vec<ClientHttpCall>,
) {
    let line = lex.line_of_offset(toks[i].offset);
    if let Some(recv) = tok_ident(toks, i)
        && matches!(ctx.lookup(recv), Some(Binding::FetcherVar))
        && is_member_dot(toks, i + 1)
        && let Some(fm) = match tok_ident(toks, i + 2) {
            Some("get") => Some(FetcherMethod::Get),
            Some("post") => Some(FetcherMethod::Post),
            Some("call") => Some(FetcherMethod::Call),
            Some("raw") => Some(FetcherMethod::Raw),
            _ => None,
        }
        && let Some(open) = call_open_after_callee(toks, i + 2)
        && let Some(close) = matching_delim(toks, open, b'(', b')')
    {
        emit_fetcher_call(
            fm,
            &split_top_level(&toks[open + 1..close], b',', false),
            rel_path,
            line,
            ctx,
            calls,
        );
        return;
    }

    if let Some(name) = tok_ident(toks, i)
        && !is_prop_access(toks, i)
    {
        match ctx.lookup(name) {
            Some(Binding::FetcherMethod(fm)) => {
                if let Some(open) = call_open_after_callee(toks, i)
                    && let Some(close) = matching_delim(toks, open, b'(', b')')
                {
                    emit_fetcher_call(
                        *fm,
                        &split_top_level(&toks[open + 1..close], b',', false),
                        rel_path,
                        line,
                        ctx,
                        calls,
                    );
                }
            }
            Some(Binding::FetchWrapper(w)) => {
                if let Some(open) = call_open_after_callee(toks, i)
                    && let Some(close) = matching_delim(toks, open, b'(', b')')
                {
                    let args = split_top_level(&toks[open + 1..close], b',', false);
                    if let Some(path_arg) = args.get(w.path_param_idx) {
                        let def = w.default_method.as_deref().unwrap_or("GET");
                        let methods = match w.init_param_idx.and_then(|idx| args.get(idx)) {
                            None => Some(vec![def.to_string()]),
                            Some(init_arg) => eval_init_methods(init_arg, ctx, def),
                        };
                        if let Some(ms) = methods {
                            emit_pairs(
                                &ms,
                                &eval_url_paths(path_arg, &w.url_prefix, ctx),
                                rel_path,
                                line,
                                calls,
                            );
                        }
                    }
                }
            }
            _ if name == "fetch" && !ctx.in_skip_direct_fetch() => {
                if let Some(open) = call_open_after_callee(toks, i)
                    && let Some(close) = matching_delim(toks, open, b'(', b')')
                {
                    let args = split_top_level(&toks[open + 1..close], b',', false);
                    if let Some(url_arg) = args.first() {
                        let methods = match args.get(1) {
                            None => Some(vec!["GET".to_string()]),
                            Some(init_arg) => eval_init_methods(init_arg, ctx, "GET"),
                        };
                        if let Some(ms) = methods {
                            emit_pairs(
                                &ms,
                                &eval_url_paths(url_arg, "", ctx),
                                rel_path,
                                line,
                                calls,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn emit_fetcher_call(
    fm: FetcherMethod,
    args: &[&[WebTok]],
    rel_path: &str,
    line: usize,
    ctx: &Context,
    calls: &mut Vec<ClientHttpCall>,
) {
    match fm {
        FetcherMethod::Get | FetcherMethod::Post => {
            if let Some(path_arg) = args.first() {
                let m = if fm == FetcherMethod::Get {
                    "GET"
                } else {
                    "POST"
                };
                emit_pairs(
                    &[m.to_string()],
                    &eval_fetcher_paths(path_arg, ctx),
                    rel_path,
                    line,
                    calls,
                );
            }
        }
        FetcherMethod::Call | FetcherMethod::Raw => {
            if let (Some(m_arg), Some(p_arg)) = (args.first(), args.get(1))
                && let Some(ms) = eval_methods(m_arg, ctx, &BTreeMap::new())
            {
                emit_pairs(&ms, &eval_fetcher_paths(p_arg, ctx), rel_path, line, calls);
            }
        }
    }
}

fn emit_pairs(
    methods: &[String],
    paths: &[String],
    rel_path: &str,
    line: usize,
    calls: &mut Vec<ClientHttpCall>,
) {
    for method in methods {
        for path in paths {
            calls.push(ClientHttpCall {
                client: "web".to_string(),
                method: method.clone(),
                path: path.clone(),
                source_file: rel_path.to_string(),
                line,
            });
        }
    }
}

fn eval_fetcher_paths(expr: &[WebTok], ctx: &Context) -> Vec<String> {
    eval_normalized_paths(expr, "", true, ctx)
}

fn eval_url_paths(expr: &[WebTok], prefix: &str, ctx: &Context) -> Vec<String> {
    eval_normalized_paths(expr, prefix, false, ctx)
}

fn eval_normalized_paths(
    expr: &[WebTok],
    prefix: &str,
    ensure_api_prefix: bool,
    ctx: &Context,
) -> Vec<String> {
    let mut out = BTreeSet::new();
    for v in eval_expr(expr, ctx, &BTreeMap::new(), 0) {
        let raw = match v {
            Val::Text(s) if !is_external_url(&s) => {
                if ensure_api_prefix {
                    if s.starts_with("/api/") || s == "/api" {
                        s
                    } else if s.starts_with('/') {
                        format!("/api{s}")
                    } else {
                        format!("/api/{s}")
                    }
                } else if prefix.is_empty() {
                    s
                } else {
                    format!("{prefix}{s}")
                }
            }
            Val::QueryOnly if !ensure_api_prefix && !prefix.is_empty() => prefix.to_string(),
            _ => continue,
        };
        if !is_external_url(&raw)
            && let Some(norm) = normalize_api_path(&raw)
        {
            out.insert(norm);
        }
    }
    out.into_iter().collect()
}

fn is_external_url(raw: &str) -> bool {
    let t = raw.trim();
    ["http://", "https://", "ws://", "wss://", "//"]
        .iter()
        .any(|p| t.starts_with(p))
}

fn eval_init_methods(
    init_arg: &[WebTok],
    ctx: &Context,
    default_method: &str,
) -> Option<Vec<String>> {
    let close = matching_delim(init_arg, 0, b'{', b'}')?;
    for field in split_top_level(&init_arg[1..close], b',', false) {
        if tok_ident(field, 0) == Some("method") {
            return tok_punct(field, 1, b':')
                .then(|| eval_methods(&field[2..], ctx, &BTreeMap::new()))
                .flatten();
        }
    }
    Some(vec![default_method.to_string()])
}

fn eval_methods(
    expr: &[WebTok],
    ctx: &Context,
    bindings: &BTreeMap<String, ArgBinding>,
) -> Option<Vec<String>> {
    let methods: BTreeSet<String> = eval_expr(expr, ctx, bindings, 0)
        .into_iter()
        .filter_map(|v| match v {
            Val::Text(s) => {
                let up = s.trim().to_ascii_uppercase();
                matches!(
                    up.as_str(),
                    "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS"
                )
                .then_some(up)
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
        let (cond, t_br, f_br) = (
            &toks[..q_idx],
            &toks[q_idx + 1..colon_idx],
            &toks[colon_idx + 1..],
        );
        if let Some(present) = eval_param_presence(cond, bindings) {
            return eval_expr(if present { t_br } else { f_br }, ctx, bindings, depth + 1);
        }
        let mut out = eval_expr(t_br, ctx, bindings, depth + 1);
        out.extend(eval_expr(f_br, ctx, bindings, depth + 1));
        return collapse_query_if_only(out);
    }
    let plus_parts = split_top_level(toks, b'+', false);
    if plus_parts.len() > 1 {
        let mut acc = Vec::new();
        for (idx, part) in plus_parts.into_iter().enumerate() {
            let vals = eval_expr(part, ctx, bindings, depth + 1);
            if vals.is_empty() {
                return Vec::new();
            }
            acc = if idx == 0 {
                vals
            } else {
                concat_val_sets(&acc, &vals)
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
            WebTokKind::Ident(id) => {
                if let Some(arg) = bindings.get(id) {
                    return match arg {
                        ArgBinding::Omitted => vec![Val::Text(String::new())],
                        ArgBinding::Provided(v) => v.clone(),
                    };
                }
                if matches!(
                    id.as_str(),
                    "origin" | "serverOrigin" | "baseUrl" | "apiOrigin"
                ) {
                    return vec![Val::Origin];
                }
                match ctx.lookup(id) {
                    Some(Binding::Value(v)) => v.clone(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
    }
    if is_query_expr(toks) {
        return vec![Val::QueryOnly];
    }
    if let Some(callee) = tok_ident(toks, 0)
        && let Some(open) = call_open_after_callee(toks, 0)
        && let Some(close) = matching_delim(toks, open, b'(', b')')
        && close + 1 == toks.len()
        && let Some(Binding::PathHelper(helper)) = ctx.lookup(callee)
    {
        let args = split_top_level(&toks[open + 1..close], b',', false);
        let sub_bindings: BTreeMap<_, _> = helper
            .params
            .iter()
            .enumerate()
            .map(|(idx, p_name)| {
                let binding = match args.get(idx) {
                    None => ArgBinding::Omitted,
                    Some(arg_toks) => {
                        let ev = eval_expr(arg_toks, ctx, bindings, depth + 1);
                        ArgBinding::Provided(if ev.is_empty() {
                            vec![Val::Text("{param}".to_string())]
                        } else {
                            ev
                        })
                    }
                };
                (p_name.clone(), binding)
            })
            .collect();
        return eval_expr(&helper.body, ctx, &sub_bindings, depth + 1);
    }
    Vec::new()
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
            TemplatePart::Text(s) => {
                if s.starts_with('?')
                    && acc
                        .iter()
                        .all(|v| matches!(v, Val::Text(t) if !t.is_empty()))
                {
                    vec![Val::QueryOnly]
                } else {
                    vec![Val::Text(s.clone())]
                }
            }
            TemplatePart::Expr(expr) => {
                let evaluated = eval_expr(expr, ctx, bindings, depth + 1);
                if !evaluated.is_empty() {
                    evaluated
                } else if acc.iter().any(|v| {
                    matches!(v, Val::QueryOnly) || matches!(v, Val::Text(s) if s.contains('?'))
                }) {
                    vec![Val::QueryOnly]
                } else {
                    vec![Val::Text("{param}".to_string())]
                }
            }
        };
        acc = concat_val_sets(&acc, &rhs);
    }
    acc
}

fn concat_val_sets(lhs: &[Val], rhs: &[Val]) -> Vec<Val> {
    let mut out = Vec::new();
    for a in lhs {
        for b in rhs {
            let combined = match (a, b) {
                (Val::Origin, Val::Origin) => Val::Origin,
                (Val::Origin, Val::QueryOnly) | (Val::QueryOnly, _) => Val::QueryOnly,
                (Val::Origin, Val::Text(t)) => Val::Text(t.clone()),
                (Val::Text(s), Val::QueryOnly) => {
                    if s.is_empty() {
                        Val::QueryOnly
                    } else {
                        Val::Text(s.clone())
                    }
                }
                (Val::Text(s), Val::Origin) => Val::Text(format!("{s}{{param}}")),
                (Val::Text(a_s), Val::Text(b_s)) => Val::Text(if a_s.contains('?') {
                    a_s.clone()
                } else {
                    format!("{a_s}{b_s}")
                }),
            };
            if !out.contains(&combined) {
                out.push(combined);
            }
        }
    }
    out
}

fn collapse_query_if_only(vals: Vec<Val>) -> Vec<Val> {
    let has_q = vals.iter().any(|v| matches!(v, Val::QueryOnly));
    let all_q_or_empty = vals
        .iter()
        .all(|v| matches!(v, Val::QueryOnly) || matches!(v, Val::Text(s) if s.is_empty()));
    if has_q && all_q_or_empty {
        return vec![Val::QueryOnly];
    }
    let mut out = Vec::new();
    for v in vals {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

fn is_query_expr(toks: &[WebTok]) -> bool {
    (matches!(tok_ident(toks, 0), Some("qs" | "queryString" | "locatorQs"))
        && call_open_after_callee(toks, 0)
            .and_then(|o| matching_delim(toks, o, b'(', b')'))
            .is_some_and(|c| c + 1 == toks.len()))
        || (tok_ident(toks, 0) == Some("new") && tok_ident(toks, 1) == Some("URLSearchParams"))
}

fn eval_param_presence(cond: &[WebTok], bindings: &BTreeMap<String, ArgBinding>) -> Option<bool> {
    let c = strip_outer_parens_and_ts(cond);
    (c.len() == 1)
        .then(|| tok_ident(c, 0).and_then(|id| bindings.get(id)))
        .flatten()
        .map(|b| !matches!(b, ArgBinding::Omitted))
}

fn strip_outer_parens_and_ts(mut toks: &[WebTok]) -> &[WebTok] {
    loop {
        if toks.len() >= 2
            && tok_punct(toks, 0, b'(')
            && matching_delim(toks, 0, b'(', b')') == Some(toks.len() - 1)
        {
            toks = &toks[1..toks.len() - 1];
            continue;
        }
        if toks.last().is_some_and(|t| tok_punct_is(t, b'!')) {
            toks = &toks[..toks.len() - 1];
            continue;
        }
        let mut d = Delims::default();
        if let Some(cut) = toks.iter().enumerate().find_map(|(idx, t)| {
            let cut = d.is_top(false)
                && idx > 0
                && matches!(t.kind, WebTokKind::Ident(ref k) if k == "as" || k == "satisfies");
            d.step(t, false);
            cut.then_some(idx)
        }) {
            toks = &toks[..cut];
            continue;
        }
        break;
    }
    toks
}

fn find_top_level_ternary(toks: &[WebTok]) -> Option<(usize, usize)> {
    let (mut d, mut q_idx, mut nested_q) = (Delims::default(), None, 0usize);
    for (idx, t) in toks.iter().enumerate() {
        if d.is_top(false) {
            if tok_punct_is(t, b'?') {
                if q_idx.is_none() {
                    q_idx = Some(idx);
                } else {
                    nested_q += 1;
                }
            } else if tok_punct_is(t, b':') && q_idx.is_some() {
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

fn call_open_after_callee(toks: &[WebTok], idx: usize) -> Option<usize> {
    if tok_punct(toks, idx + 1, b'(') {
        Some(idx + 1)
    } else if matches!(
        toks.get(idx + 1).map(|t| &t.kind),
        Some(WebTokKind::OptChain)
    ) && tok_punct(toks, idx + 2, b'(')
    {
        Some(idx + 2)
    } else if tok_punct(toks, idx + 1, b'<')
        && let Some(gt) = matching_angle_close(toks, idx + 1)
        && tok_punct(toks, gt + 1, b'(')
    {
        Some(gt + 1)
    } else {
        None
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
        if d.is_top(false) && tok_punct_is(t, b';') {
            return None;
        }
        if d.is_top(false) && tok_punct_is(t, b'>') && d.angle == 1 {
            return Some(idx);
        }
        if !d.step(t, true) {
            return None;
        }
    }
    None
}

fn matching_delim(toks: &[WebTok], open_idx: usize, open_ch: u8, close_ch: u8) -> Option<usize> {
    if !tok_punct(toks, open_idx, open_ch) {
        return None;
    }
    let mut depth = 0usize;
    for (idx, t) in toks.iter().enumerate().skip(open_idx) {
        if tok_punct_is(t, open_ch) {
            depth += 1;
        } else if tok_punct_is(t, close_ch) {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn split_top_level(toks: &[WebTok], sep: u8, track_angle: bool) -> Vec<&[WebTok]> {
    let (mut out, mut d, mut start) = (Vec::new(), Delims::default(), 0usize);
    for (idx, t) in toks.iter().enumerate() {
        if d.is_top(track_angle) && tok_punct_is(t, sep) {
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

fn find_assign_after_pattern(toks: &[WebTok], mut k: usize) -> Option<usize> {
    if tok_punct(toks, k, b':') {
        k = find_assign_or_semi(toks, k + 1);
    }
    tok_punct(toks, k, b'=').then_some(k)
}

fn find_assign_or_semi(toks: &[WebTok], start: usize) -> usize {
    let mut d = Delims::default();
    for (idx, t) in toks.iter().enumerate().skip(start) {
        if d.is_top(true) && (tok_punct_is(t, b'=') || tok_punct_is(t, b';')) {
            return idx;
        }
        d.step(t, true);
    }
    toks.len()
}

fn find_decl_end(toks: &[WebTok], start: usize, stop_at_comma: bool) -> usize {
    let mut d = Delims::default();
    for (idx, t) in toks.iter().enumerate().skip(start) {
        if d.is_top(false) && (tok_punct_is(t, b';') || (stop_at_comma && tok_punct_is(t, b','))) {
            return idx;
        }
        if !d.step(t, false) {
            return idx;
        }
    }
    toks.len()
}

fn tok_ident(toks: &[WebTok], idx: usize) -> Option<&str> {
    match toks.get(idx).map(|t| &t.kind) {
        Some(WebTokKind::Ident(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn tok_ident_is(tok: &WebTok, expected: &str) -> bool {
    matches!(&tok.kind, WebTokKind::Ident(s) if s == expected)
}

fn tok_punct(toks: &[WebTok], idx: usize, ch: u8) -> bool {
    toks.get(idx).is_some_and(|t| tok_punct_is(t, ch))
}

fn tok_punct_is(tok: &WebTok, ch: u8) -> bool {
    matches!(tok.kind, WebTokKind::Punct(c) if c == ch)
}

fn is_member_dot(toks: &[WebTok], idx: usize) -> bool {
    toks.get(idx)
        .is_some_and(|t| matches!(t.kind, WebTokKind::Punct(b'.') | WebTokKind::OptChain))
}

fn is_prop_access(toks: &[WebTok], idx: usize) -> bool {
    idx > 0 && is_member_dot(toks, idx - 1)
}

fn is_decl_keyword_before(toks: &[WebTok], idx: usize) -> bool {
    idx > 0
        && matches!(
            tok_ident(toks, idx - 1),
            Some("const" | "let" | "var" | "function")
        )
}
