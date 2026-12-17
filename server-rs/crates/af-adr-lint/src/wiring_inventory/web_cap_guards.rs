use std::collections::{BTreeMap, BTreeSet};

use super::cap_guards::{
    Beh, CallTarget, CapRef, CapVal, Claim, FnKey, Site, Tracker, add_sites, disabled_claims,
};
use super::web_extract::{
    Delims, WebTok, WebTokKind, call_open_after_callee, extract_web_calls_with_offsets,
    find_arrow_after_params, find_fn_body_brace, find_top_level_stop, find_top_level_ternary,
    is_member_dot, is_prop_access, matching_delim, skip_type_ann, split_top_level,
    strip_outer_parens_and_ts, tok_ident, tok_punct,
};
use super::{ClientHttpCall, is_skipped_web_path};
use crate::lexer::LexedFile;

struct ParsedWebFile {
    lex: LexedFile,
    toks: Vec<WebTok>,
    calls: Vec<(ClientHttpCall, usize)>,
}

#[derive(Default)]
struct ExportGraph {
    default_exports: BTreeMap<String, String>,
    reexports: BTreeMap<FnKey, FnKey>,
    star_reexports: BTreeMap<String, Vec<String>>,
    defined: BTreeSet<FnKey>,
    recall_checks: BTreeSet<FnKey>,
    http_groups: BTreeMap<String, BTreeSet<String>>,
}

impl ExportGraph {
    fn resolve(&self, file: &str, sym: &str) -> FnKey {
        let mut cur = (file.to_string(), sym.to_string());
        for _ in 0..8 {
            if cur.1 == "default"
                && let Some(actual) = self.default_exports.get(&cur.0)
                && actual != "default"
            {
                cur.1 = actual.clone();
                continue;
            }
            if let Some(next) = self.reexports.get(&cur) {
                cur = next.clone();
                continue;
            }
            if !self.defined.contains(&cur)
                && let Some(found) = self.resolve_star(&cur.0, &cur.1, 0)
            {
                return found;
            }
            break;
        }
        cur
    }

    fn resolve_star(&self, file: &str, sym: &str, depth: usize) -> Option<FnKey> {
        if depth >= 8 {
            return None;
        }
        for target in self.star_reexports.get(file)? {
            let key = (target.clone(), sym.to_string());
            if self.defined.contains(&key) {
                return Some(key);
            }
            if let Some(next) = self.reexports.get(&key) {
                return Some(self.resolve(&next.0, &next.1));
            }
            if let Some(found) = self.resolve_star(target, sym, depth + 1) {
                return Some(found);
            }
        }
        None
    }
}

pub(super) fn is_web_source(rel: &str) -> bool {
    (rel.ends_with(".ts") || rel.ends_with(".tsx") || rel.ends_with(".js") || rel.ends_with(".jsx"))
        && !is_skipped_web_path(rel)
}

pub(super) fn analyze_web_sources(
    files: &BTreeMap<String, String>,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let all_paths: BTreeSet<String> = files
        .keys()
        .filter(|rel| is_web_source(rel))
        .cloned()
        .collect();
    let mut parsed: BTreeMap<String, ParsedWebFile> = BTreeMap::new();
    let mut exports = ExportGraph::default();

    for (rel, src) in files {
        if !is_web_source(rel) {
            continue;
        }
        let extracted = extract_web_calls_with_offsets(src, rel)?;
        collect_file_exports(&extracted.toks, rel, &all_paths, &mut exports);
        parsed.insert(
            rel.clone(),
            ParsedWebFile {
                lex: extracted.lex,
                toks: extracted.toks,
                calls: extracted.calls,
            },
        );
    }

    for (rel, pf) in &mut parsed {
        if rel.ends_with("/api/http-client.ts") {
            client_methods(pf, web_fns);
        }
    }
    for (file, name) in web_fns.keys() {
        if file == "<http-client>"
            && let Some((group, method)) = name.split_once('.')
        {
            exports
                .http_groups
                .entry(group.into())
                .or_default()
                .insert(method.into());
        }
    }
    for (rel, pf) in parsed {
        analyze_web_file(pf, &rel, &all_paths, &exports, web_fns);
    }
    Ok(())
}

fn checks_recall_gate(name: &str, signature: &[WebTok], body: &[WebTok]) -> bool {
    let (expected, binding, success): (&[&str], &str, &str) = match name {
        "recallGate" => (
            &["capabilities", "id", "connection"],
            r#"const state = capabilityState(capabilities, id); if (state.state === "available")"#,
            "return { ok: true, capability: id };",
        ),
        "useRecallGate" => (
            &["id"],
            "const gate = recallGate(snapshot.capabilities, id, connection);",
            "return gate;",
        ),
        _ => return false,
    };
    let Some(open) = signature.iter().position(|tok| tok.is_punct(b'(')) else {
        return false;
    };
    let Some(close) = matching_delim(signature, open, b'(', b')') else {
        return false;
    };
    let params: Vec<_> = split_top_level(&signature[open + 1..close], b',', false)
        .into_iter()
        .filter(|arg| !arg.is_empty())
        .collect();
    if params.len() != expected.len()
        || params.iter().zip(expected).any(|(arg, &id)| {
            tok_ident(arg, 0) != Some(id)
                || (arg.len() > 1 && !tok_punct(arg, 1, b':'))
                || arg.iter().any(|t| t.is_punct(b'='))
        })
    {
        return false;
    }
    let pattern = |code| extract_web_calls_with_offsets(code, "guard.ts").map(|f| f.toks);
    let (Ok(binding), Ok(success)) = (pattern(binding), pattern(success)) else {
        return false;
    };
    let starts = |tokens: &[WebTok], pattern: &[WebTok]| {
        tokens.len() >= pattern.len()
            && tokens
                .iter()
                .zip(pattern)
                .all(|(a, b)| match (&a.kind, &b.kind) {
                    (WebTokKind::Ident(x), WebTokKind::Ident(y))
                    | (WebTokKind::Str(x), WebTokKind::Str(y)) => x == y,
                    (WebTokKind::Punct(x), WebTokKind::Punct(y)) => x == y,
                    _ => false,
                })
    };
    let Some(start) = (0..body.len()).find(|&i| starts(&body[i..], &binding)) else {
        return false;
    };
    if body[..start]
        .iter()
        .any(|tok| matches!(tok.ident(), Some("id" | "capabilityState" | "recallGate")))
    {
        return false;
    }
    let after = start + binding.len();
    let mut guarded = false;
    for (i, tok) in body.iter().enumerate() {
        if name == "useRecallGate"
            && i >= after
            && tok.is_ident("gate")
            && !body[i - 1].is_ident("return")
            && !body[i - 1].is_punct(b'!')
            && !body[i - 1].is_punct(b'&')
        {
            return false;
        }
        if !tok.is_ident("return") {
            continue;
        }
        if tok_punct(body, i + 1, b'{')
            && tok_ident(body, i + 2) == Some("ok")
            && tok_punct(body, i + 3, b':')
            && tok_ident(body, i + 4) == Some("false")
            && tok_punct(body, i + 5, b',')
            && tok_ident(body, i + 6) == Some("reason")
            && tok_punct(body, i + 7, b':')
            && matching_delim(body, i + 1, b'{', b'}').is_some_and(|end| {
                let reason = &body[i + 8..end];
                (str_lit(reason).is_some()
                    || (reason.len() == 3
                        && tok_ident(reason, 0) == Some("state")
                        && tok_punct(reason, 1, b'.')
                        && tok_ident(reason, 2) == Some("reason")))
                    && tok_punct(body, end + 1, b';')
            })
        {
            continue;
        }
        if guarded
            || i < after
            || (name == "recallGate" && i != after)
            || !starts(&body[i..], &success)
        {
            return false;
        }
        guarded = true;
    }
    guarded
}

fn collect_file_exports(
    toks: &[WebTok],
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &mut ExportGraph,
) {
    let mut i = 0usize;
    while i < toks.len() {
        if let Some((name, start, end, next_i, is_default)) = parse_top_web_fn(toks, i) {
            if rel_path.ends_with("/lib/recall.ts")
                && checks_recall_gate(&name, &toks[i..start], &toks[start..end])
            {
                exports
                    .recall_checks
                    .insert((rel_path.into(), name.clone()));
            }
            exports.defined.insert((rel_path.into(), name.clone()));
            if is_default {
                exports.default_exports.insert(rel_path.into(), name);
            }
            i = next_i;
            continue;
        }
        if tok_ident(toks, i) == Some("export") {
            if tok_ident(toks, i + 1) == Some("default")
                && let Some(id) = tok_ident(toks, i + 2)
                && !matches!(id, "function" | "async" | "class")
            {
                exports.default_exports.insert(rel_path.into(), id.into());
                i += 3;
                continue;
            }
            if tok_punct(toks, i + 1, b'*')
                && tok_ident(toks, i + 2) == Some("from")
                && let Some(WebTokKind::Str(spec)) = toks.get(i + 3).map(|t| &t.kind)
            {
                if let Some(target) = resolve_ts_import(rel_path, spec, all_paths) {
                    exports
                        .star_reexports
                        .entry(rel_path.into())
                        .or_default()
                        .push(target);
                }
                i += 4;
                continue;
            }
            if tok_punct(toks, i + 1, b'{')
                && let Some(cb) = matching_delim(toks, i + 1, b'{', b'}')
                && tok_ident(toks, cb + 1) == Some("from")
                && let Some(WebTokKind::Str(spec)) = toks.get(cb + 2).map(|t| &t.kind)
            {
                if let Some(target) = resolve_ts_import(rel_path, spec, all_paths) {
                    for item in split_top_level(&toks[i + 2..cb], b',', false) {
                        let item = if tok_ident(item, 0) == Some("type") {
                            &item[1..]
                        } else {
                            item
                        };
                        if let Some(orig) = tok_ident(item, 0) {
                            let exported = if tok_ident(item, 1) == Some("as") {
                                tok_ident(item, 2).unwrap_or(orig)
                            } else {
                                orig
                            };
                            exports.reexports.insert(
                                (rel_path.into(), exported.into()),
                                (target.clone(), orig.into()),
                            );
                        }
                    }
                }
                i = cb + 3;
                continue;
            }
        }
        i += 1;
    }
}

fn client_methods(pf: &mut ParsedWebFile, web_fns: &mut BTreeMap<FnKey, Vec<Site>>) {
    let mut i = 0;
    while i < pf.toks.len() {
        let Some((name, start, end, next, _)) = parse_top_web_fn(&pf.toks, i) else {
            i += 1;
            continue;
        };
        i = next;
        if name != "createHttpClient" {
            continue;
        }
        let body = &pf.toks[start..end];
        for stmt in split_top_level(body, b';', false) {
            if tok_ident(stmt, 0) != Some("return") || !tok_punct(stmt, 1, b'{') {
                continue;
            }
            let Some(close) = matching_delim(stmt, 1, b'{', b'}') else {
                continue;
            };
            for section in split_top_level(&stmt[2..close], b',', false) {
                let Some(group) = tok_ident(section, 0) else {
                    continue;
                };
                if !tok_punct(section, 1, b':') || !tok_punct(section, 2, b'{') {
                    continue;
                }
                let Some(last) = matching_delim(section, 2, b'{', b'}') else {
                    continue;
                };
                for field in split_top_level(&section[3..last], b',', false) {
                    let Some(method) = tok_ident(field, 0) else {
                        continue;
                    };
                    if !tok_punct(field, 1, b':')
                        || parse_arrow_fn_span(field, 2, field.len()).is_none()
                    {
                        continue;
                    }
                    let range = field[0].offset..=field[field.len() - 1].offset;
                    pf.calls.retain(|(c, off)| {
                        if !range.contains(off) {
                            return true;
                        }
                        add_sites(
                            web_fns,
                            "<http-client>",
                            format!("{group}.{method}"),
                            vec![(
                                c.line,
                                CallTarget::Http(c.method.clone(), c.path.clone()),
                                vec![],
                            )],
                        );
                        false
                    });
                }
            }
        }
    }
}

fn statement_end(toks: &[WebTok], start: usize, stop: usize, lex: &LexedFile) -> usize {
    if tok_punct(toks, start, b'{')
        && let Some(close) = matching_delim(toks, start, b'{', b'}')
    {
        return (close + 1).min(stop);
    }
    (start + 1..stop)
        .find(|&i| {
            (tok_ident(toks, i).is_some()
                || matches!(toks[i].kind, WebTokKind::Punct(b'{' | b'!' | b'~')))
                && tok_ident(toks, i - 1) != Some("await")
                && (tok_ident(toks, i - 1).is_some()
                    || tok_punct(toks, i - 1, b')')
                    || tok_punct(toks, i - 1, b']')
                    || tok_punct(toks, i - 1, b'}')
                    || tok_punct(toks, i - 1, b'!')
                    || matches!(toks[i - 1].kind, WebTokKind::Str(_) | WebTokKind::Num))
                && lex.line_of_offset(toks[i - 1].offset) < lex.line_of_offset(toks[i].offset)
        })
        .unwrap_or(stop)
}

fn copy_source(toks: &[WebTok], start: usize, stop: usize, lex: &LexedFile) -> Option<usize> {
    let end = statement_end(toks, start, stop, lex);
    let rhs = strip_outer_parens_and_ts(toks.get(start..end)?);
    if rhs
        .iter()
        .any(|t| t.is_punct(b'=') || t.is_punct(b'?') || t.is_punct(b','))
    {
        return None;
    }
    let last = rhs.last()?;
    (start..end).find(|&i| toks[i].offset == last.offset)
}

type Binding<'a> = (&'a str, usize);

#[derive(Default)]
struct Bindings<'a> {
    scopes: BTreeMap<&'a str, Vec<(usize, usize, usize)>>,
    declarations: BTreeSet<usize>,
    local_rhs: BTreeMap<usize, usize>,
    exported: BTreeSet<usize>,
}

impl<'a> Bindings<'a> {
    fn resolve(&self, name: &'a str, at: usize) -> Binding<'a> {
        let id = self.scopes.get(name).and_then(|ranges| {
            ranges
                .iter()
                .filter(|(start, end, _)| *start <= at && at < *end)
                .min_by_key(|(start, end, _)| end - start)
                .map(|(_, _, id)| *id)
        });
        (name, id.unwrap_or(usize::MAX))
    }

    fn bind(&mut self, toks: &'a [WebTok], i: usize, start: usize, end: usize) {
        if let Some(name) = tok_ident(toks, i) {
            self.scopes.entry(name).or_default().push((start, end, i));
            self.declarations.insert(i);
        }
    }

    fn params(&mut self, toks: &'a [WebTok], open: usize, close: usize, end: usize) {
        let mut pos = open + 1;
        for param in split_top_level(&toks[open + 1..close], b',', true) {
            self.bind(toks, pos, open, end);
            pos += param.len() + 1;
        }
    }

    fn declaration(
        &mut self,
        lex: &LexedFile,
        toks: &'a [WebTok],
        decl: usize,
        start: usize,
        end: usize,
    ) {
        let exported = decl > 0 && tok_ident(toks, decl - 1) == Some("export");
        let mut i = decl + 1;
        while i < end && tok_ident(toks, i).is_some() {
            self.bind(toks, i, start, end);
            if exported {
                self.exported.insert(i);
            }
            let eq = skip_type_ann(toks, i + 1);
            let stop = if tok_punct(toks, eq, b'=') {
                let stop = find_top_level_stop(toks, eq + 1, b",;", false);
                let stop = statement_end(toks, eq + 1, stop, lex);
                if !exported && let Some(last) = copy_source(toks, eq + 1, stop, lex) {
                    self.local_rhs.insert(last, i);
                }
                stop
            } else {
                eq
            };
            if !tok_punct(toks, stop, b',') {
                break;
            }
            i = stop + 1;
        }
    }

    fn collect(toks: &'a [WebTok], lex: &LexedFile) -> Self {
        let mut result = Self::default();
        let mut blocks = vec![(0, toks.len())];
        let mut functions = Vec::new();
        for (i, tok) in toks.iter().enumerate() {
            if tok.is_punct(b'{')
                && let Some(end) = matching_delim(toks, i, b'{', b'}')
            {
                blocks.push((i + 1, end));
            }
            if blocks.len() > 1 && blocks.last().is_some_and(|(_, end)| *end == i) {
                blocks.pop();
            }
            if matches!(tok.ident(), Some("const" | "let" | "var"))
                && !is_prop_access(toks, i)
                && let Some(&(start, end)) = blocks.last()
            {
                let in_for = i >= 2
                    && tok_punct(toks, i - 1, b'(')
                    && (tok_ident(toks, i - 2) == Some("for")
                        || (i >= 3
                            && tok_ident(toks, i - 2) == Some("await")
                            && tok_ident(toks, i - 3) == Some("for")));
                if tok.is_ident("var") {
                    let (lo, hi) = functions
                        .iter()
                        .rev()
                        .copied()
                        .find(|&(a, b)| a <= i && i < b)
                        .unwrap_or((0, toks.len()));
                    result.declaration(lex, toks, i, lo, hi);
                } else if in_for && let Some(close) = matching_delim(toks, i - 1, b'(', b')') {
                    let stop = find_top_level_stop(toks, close + 1, b";", false);
                    result.declaration(lex, toks, i, i, statement_end(toks, close + 1, stop, lex));
                } else {
                    result.declaration(lex, toks, i, start, end);
                }
            }
            if tok.is_ident("function") && !is_prop_access(toks, i) {
                let open = i + 1 + usize::from(tok_ident(toks, i + 1).is_some());
                if tok_punct(toks, open, b'(')
                    && let Some(close) = matching_delim(toks, open, b'(', b')')
                    && let Some(body) = find_fn_body_brace(toks, close + 1)
                    && let Some(end) = matching_delim(toks, body, b'{', b'}')
                {
                    functions.push((body + 1, end));
                    result.params(toks, open, close, end);
                }
            }
            if !matches!(tok.kind, WebTokKind::Arrow) || i == 0 {
                continue;
            }
            let stop = find_top_level_stop(toks, i + 1, b",;", false);
            let end = statement_end(toks, i + 1, stop, lex);
            if tok_punct(toks, i + 1, b'{') {
                functions.push((i + 2, end.saturating_sub(1)));
            }
            if tok_punct(toks, i - 1, b')') {
                let mut depth = 1;
                for open in (0..i - 1).rev() {
                    if toks[open].is_punct(b')') {
                        depth += 1;
                    }
                    if toks[open].is_punct(b'(') {
                        depth -= 1;
                        if depth == 0 {
                            result.params(toks, open, i - 1, end);
                            break;
                        }
                    }
                }
            } else {
                result.bind(toks, i - 1, i - 1, end);
            }
        }
        result
    }
}

fn client_name(name: &str) -> bool {
    matches!(name, "client" | "api") || name.ends_with("Client")
}

fn client_sources(expr: &[WebTok]) -> BTreeSet<&str> {
    let mut pending = vec![expr];
    let mut sources = BTreeSet::new();
    while let Some(expr) = pending.pop() {
        let mut depth = Delims::default();
        let mut start = 0;
        let mut callee = None;
        for (i, t) in expr.iter().enumerate() {
            depth.step(t, false);
            if depth.is_top(false) {
                if matches!(
                    t.kind,
                    WebTokKind::Nullish | WebTokKind::Punct(b'?' | b':' | b'|' | b'&' | b'=')
                ) {
                    pending.push(&expr[start..i]);
                    start = i + 1;
                }
                if callee.is_none()
                    && let Some(open) = call_open_after_callee(expr, i)
                    && matching_delim(expr, open, b'(', b')') == Some(expr.len() - 1)
                {
                    callee = Some(&expr[..=i]);
                }
            }
        }
        if start != 0 {
            pending.push(&expr[start..]);
        } else if tok_ident(expr, 0) == Some("await") {
            pending.push(&expr[1..]);
        } else if let Some(value) = callee {
            pending.push(value);
        } else {
            let value = strip_outer_parens_and_ts(expr);
            if value.len() < expr.len() {
                pending.push(value);
            } else if let Some(name) = value.last().and_then(WebTok::ident)
                && (value.len() == 1
                    || (client_name(name) && is_prop_access(value, value.len() - 1)))
            {
                sources.insert(name);
            }
        }
    }
    sources
}

fn client_receivers<'a>(
    toks: &'a [WebTok],
    module: &[usize],
    lex: &LexedFile,
) -> BTreeSet<&'a str> {
    let mut names = BTreeSet::new();
    let mut links: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut pending = Vec::new();
    for &i in module {
        let Some(name) = tok_ident(toks, i) else {
            continue;
        };
        if client_name(name) {
            pending.push(name);
        }
        if is_prop_access(toks, i) {
            continue;
        }
        let eq = if i > 0
            && (tok_punct(toks, i - 1, b',')
                || matches!(tok_ident(toks, i - 1), Some("let" | "const" | "var")))
        {
            skip_type_ann(toks, i + 1)
        } else {
            i + 1
        };
        if tok_punct(toks, eq, b'=') && !tok_punct(toks, eq + 1, b'=') {
            let stop = find_top_level_stop(toks, eq + 1, b",;", false);
            let stop = statement_end(toks, eq + 1, stop, lex);
            for value in client_sources(&toks[eq + 1..stop]) {
                links.entry(value).or_default().push(name);
            }
        }
    }
    while let Some(name) = pending.pop() {
        if names.insert(name)
            && let Some(copies) = links.get(name)
        {
            pending.extend(copies);
        }
    }
    names
}

fn module_group_origins<'a>(
    toks: &[WebTok],
    module: &[usize],
    groups: &'a BTreeMap<String, BTreeSet<String>>,
    lex: &LexedFile,
) -> Vec<(&'a str, usize)> {
    let names = client_receivers(toks, module, lex);
    let mut receivers = BTreeSet::new();
    for &i in module {
        if tok_ident(toks, i).is_some_and(|n| names.contains(n)) {
            receivers.insert(i);
        }
        if tok_punct(toks, i, b'!') && i > 0 && receivers.contains(&(i - 1)) {
            receivers.insert(i);
        }
        if tok_punct(toks, i, b'(')
            && (i == 0
                || tok_ident(toks, i - 1).is_none()
                || matches!(
                    tok_ident(toks, i - 1),
                    Some("await" | "return" | "default" | "void")
                ))
            && let Some(close) = matching_delim(toks, i, b'(', b')')
            && !client_sources(&toks[i + 1..close]).is_disjoint(&names)
        {
            receivers.insert(close);
        }
        if receivers.contains(&i)
            && let Some(open) = call_open_after_callee(toks, i)
            && let Some(close) = matching_delim(toks, open, b'(', b')')
        {
            receivers.insert(close);
        }
    }
    let receiver = |i: usize| receivers.contains(&i);
    let mut pending = Vec::new();
    for &i in module {
        if i >= 2
            && is_prop_access(toks, i)
            && let Some(key) = tok_ident(toks, i)
            && let Some((group, methods)) = groups.get_key_value(key)
            && (receiver(i - 2)
                || (is_member_dot(toks, i + 1)
                    && tok_ident(toks, i + 2).is_some_and(|m| methods.contains(m))))
        {
            pending.push((group.as_str(), i));
        }
        if tok_punct(toks, i, b'[')
            && i > 0
            && (receiver(i - 1) || (i >= 2 && is_member_dot(toks, i - 1) && receiver(i - 2)))
            && let Some(close) = matching_delim(toks, i, b'[', b']')
        {
            if let Some(key) = str_lit(&toks[i + 1..close]) {
                if let Some((group, _)) = groups.get_key_value(&key) {
                    pending.push((group.as_str(), close));
                }
            } else {
                pending.extend(groups.keys().map(|g| (g.as_str(), close)));
            }
        }
        if tok_punct(toks, i, b'{')
            && let Some(close) = matching_delim(toks, i, b'{', b'}')
        {
            let eq = skip_type_ann(toks, close + 1);
            if !tok_punct(toks, eq, b'=') {
                continue;
            }
            let stop = find_top_level_stop(toks, eq + 1, b",;", false);
            let rhs = &toks[eq + 1..statement_end(toks, eq + 1, stop, lex)];
            if client_sources(rhs).is_disjoint(&names) {
                continue;
            }
            for field in split_top_level(&toks[i + 1..close], b',', false) {
                if let Some(key) = tok_ident(field, 0) {
                    if let Some((group, _)) = groups.get_key_value(key) {
                        pending.push((group.as_str(), close));
                    }
                } else {
                    pending.extend(groups.keys().map(|g| (g.as_str(), close)));
                }
            }
        }
    }
    pending
}

fn module_client_sites(
    toks: &[WebTok],
    module: &[usize],
    groups: &BTreeMap<String, BTreeSet<String>>,
    lex: &LexedFile,
) -> Vec<Site> {
    let mut pending = module_group_origins(toks, module, groups, lex);
    if pending.is_empty() {
        return vec![];
    }
    let bindings = Bindings::collect(toks, lex);
    let mut copies: BTreeMap<usize, BTreeSet<Binding>> = BTreeMap::new();
    let mut uses: BTreeMap<Binding, Vec<usize>> = BTreeMap::new();
    for (&end, &index) in &bindings.local_rhs {
        if let Some(name) = tok_ident(toks, index) {
            let id = bindings.resolve(name, index);
            if !bindings.exported.contains(&index) && !bindings.exported.contains(&id.1) {
                copies.entry(end).or_default().insert(id);
            }
        }
    }
    for i in 0..toks.len() {
        let Some(name) = tok_ident(toks, i) else {
            continue;
        };
        if is_prop_access(toks, i) || bindings.declarations.contains(&i) {
            continue;
        }
        let id = bindings.resolve(name, i);
        if tok_punct(toks, i + 1, b'=') && !tok_punct(toks, i + 2, b'=') {
            if (i == 0 || tok_punct(toks, i - 1, b';'))
                && id.1 != usize::MAX
                && !bindings.exported.contains(&id.1)
            {
                let end = find_top_level_stop(toks, i + 2, b",;", false);
                if (end == toks.len() || tok_punct(toks, end, b';'))
                    && let Some(last) = copy_source(toks, i + 2, end, lex)
                {
                    copies.entry(last).or_default().insert(id);
                }
            }
        } else {
            uses.entry(id).or_default().push(i);
        }
    }
    let mut seen = BTreeSet::new();
    let mut sites = vec![];
    while let Some((group, i)) = pending.pop() {
        if !seen.insert((group, i)) {
            continue;
        }
        let member = if is_member_dot(toks, i + 1) {
            tok_ident(toks, i + 2)
        } else if tok_punct(toks, i + 1, b'[')
            && tok_punct(toks, i + 3, b']')
            && let Some(WebTokKind::Str(key)) = toks.get(i + 2).map(|t| &t.kind)
        {
            Some(key.as_str())
        } else if let Some(aliases) = copies.get(&i) {
            let mut unresolved = false;
            for alias in aliases {
                if let Some(refs) = uses.get(alias) {
                    pending.extend(refs.iter().map(|&at| (group, at)));
                } else {
                    unresolved = true;
                }
            }
            if !unresolved {
                continue;
            }
            None
        } else {
            None
        };
        let member = member.filter(|key| groups[group].contains(*key));
        for method in &groups[group] {
            if member.is_some_and(|key| key != method) {
                continue;
            }
            sites.push((
                lex.line_of_offset(toks[i].offset),
                CallTarget::Fn("<http-client>".into(), format!("{group}.{method}"), false),
                vec![],
            ));
        }
    }
    sites
}

fn analyze_web_file(
    pf: ParsedWebFile,
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) {
    let is_jsx_file = rel_path.ends_with(".tsx") || rel_path.ends_with(".jsx");
    let (imports, ns_imports) = parse_ts_imports(&pf.toks, rel_path, all_paths, exports);
    let keyed_calls = pf
        .calls
        .into_iter()
        .map(|(c, off)| {
            let line = c.line;
            (c, (line, off))
        })
        .collect();
    let mut tr = Tracker::new(keyed_calls, false);
    let mut functions = Vec::new();
    let mut module = Vec::new();
    let mut i = 0usize;
    while i < pf.toks.len() {
        if let Some((name, start, end, next, _)) = parse_top_web_fn(&pf.toks, i) {
            functions.push((name, start, end));
            i = next;
        } else {
            module.push(i);
            i += 1;
        }
    }
    let unresolved = module_client_sites(&pf.toks, &module, &exports.http_groups, &pf.lex);
    if !unresolved.is_empty() {
        add_sites(web_fns, rel_path, "<module>".into(), unresolved);
    }
    for (fn_name, b_start, b_close) in functions {
        let body = &pf.toks[b_start..b_close];
        let is_component = is_jsx_file && body_has_jsx(body);
        tr.sites.clear();
        tr.active.clear();
        tr.in_handler = false;
        let mut ctx = WebCtx {
            tr: &mut tr,
            fns: web_fns,
            file: rel_path.into(),
            owner: fn_name.clone(),
            lex: &pf.lex,
            imports: &imports,
            ns_imports: &ns_imports,
            exports,
            scopes: vec![BTreeMap::new()],
            local_handlers: BTreeSet::new(),
            is_component,
            is_jsx_file,
            in_query: false,
        };
        ctx.scan_block_or_expr(body, true);
        let sites = std::mem::take(&mut ctx.tr.sites);
        add_sites(ctx.fns, rel_path, fn_name, sites);
    }
    let mod_sites = tr.finish();
    if !mod_sites.is_empty() {
        add_sites(web_fns, rel_path, "<module>".into(), mod_sites);
    }
}

fn body_has_jsx(toks: &[WebTok]) -> bool {
    (0..toks.len()).any(|idx| is_jsx_start(toks, idx))
}

fn is_jsx_start(toks: &[WebTok], idx: usize) -> bool {
    if !tok_punct(toks, idx, b'<') {
        return false;
    }
    if idx > 0 {
        let prev = &toks[idx - 1];
        match &prev.kind {
            WebTokKind::Ident(s)
                if !matches!(
                    s.as_str(),
                    "return"
                        | "yield"
                        | "await"
                        | "typeof"
                        | "case"
                        | "default"
                        | "else"
                        | "do"
                        | "in"
                        | "of"
                ) =>
            {
                return false;
            }
            WebTokKind::Num | WebTokKind::Str(_) | WebTokKind::Template(_) | WebTokKind::Regex => {
                return false;
            }
            WebTokKind::Punct(b')' | b']') => return false,
            _ => {}
        }
    }
    if tok_punct(toks, idx + 1, b'>') {
        return true;
    }
    let Some(tag) = tok_ident(toks, idx + 1) else {
        return false;
    };
    if !is_jsx_tag(tag) {
        return false;
    }
    let mut k = idx + 2;
    while is_member_dot(toks, k) && tok_ident(toks, k + 1).is_some() {
        k += 2;
    }
    match toks.get(k).map(|t| &t.kind) {
        Some(WebTokKind::Punct(b'>')) => true,
        Some(WebTokKind::Punct(b'/')) => tok_punct(toks, k + 1, b'>'),
        Some(WebTokKind::Ident(_)) => true,
        Some(WebTokKind::Punct(b'{')) => tok_punct(toks, k + 1, b'.'),
        _ => false,
    }
}

fn is_jsx_tag(tag: &str) -> bool {
    tag.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        || matches!(
            tag,
            "a" | "article"
                | "aside"
                | "button"
                | "details"
                | "dialog"
                | "div"
                | "fieldset"
                | "footer"
                | "form"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "header"
                | "input"
                | "label"
                | "li"
                | "main"
                | "menu"
                | "nav"
                | "ol"
                | "option"
                | "p"
                | "section"
                | "select"
                | "span"
                | "summary"
                | "table"
                | "tbody"
                | "td"
                | "textarea"
                | "tr"
                | "ul"
        )
}

fn parse_ts_imports(
    toks: &[WebTok],
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
) -> (BTreeMap<String, FnKey>, BTreeMap<String, String>) {
    let (mut map, mut ns_map, mut i) = (BTreeMap::new(), BTreeMap::new(), 0usize);
    while i < toks.len() {
        if tok_ident(toks, i) != Some("import") || is_prop_access(toks, i) {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < toks.len() {
            if tok_punct(toks, end, b';') {
                break;
            }
            if tok_ident(toks, end) == Some("from")
                && matches!(toks.get(end + 1).map(|t| &t.kind), Some(WebTokKind::Str(_)))
            {
                end += 2;
                break;
            }
            end += 1;
        }
        let s = &toks[i..end.min(toks.len())];
        i = (end + usize::from(tok_punct(toks, end, b';'))).min(toks.len());
        if tok_ident(s, 1) == Some("type") {
            continue;
        }
        let Some(fp) = s.iter().position(|t| t.is_ident("from")) else {
            continue;
        };
        let Some(WebTokKind::Str(spec)) = s.get(fp + 1).map(|t| &t.kind) else {
            continue;
        };
        let Some(res) = resolve_ts_import(rel_path, spec, all_paths)
            .or_else(|| (spec == "@tanstack/react-query").then(|| spec.clone()))
        else {
            continue;
        };
        let clause = &s[1..fp];
        if tok_punct(clause, 0, b'*')
            && tok_ident(clause, 1) == Some("as")
            && let Some(ns) = tok_ident(clause, 2)
        {
            ns_map.insert(ns.into(), res);
            continue;
        }
        if let Some(def_local) = tok_ident(clause, 0) {
            let resolved = exports.resolve(&res, "default");
            map.insert(def_local.into(), resolved);
        }
        if let Some(ob) = clause.iter().position(|t| t.is_punct(b'{'))
            && let Some(cb) = matching_delim(clause, ob, b'{', b'}')
        {
            for item in split_top_level(&clause[ob + 1..cb], b',', false) {
                if tok_ident(item, 0) == Some("type") {
                    continue;
                }
                if let Some(orig) = tok_ident(item, 0) {
                    let loc = if tok_ident(item, 1) == Some("as") {
                        tok_ident(item, 2).unwrap_or(orig)
                    } else {
                        orig
                    };
                    let resolved = exports.resolve(&res, orig);
                    map.insert(loc.into(), resolved);
                }
            }
        }
    }
    (map, ns_map)
}

fn resolve_ts_import(from_file: &str, spec: &str, all_paths: &BTreeSet<String>) -> Option<String> {
    let base = if let Some(rest) = spec.strip_prefix("@/") {
        let src_prefix = from_file
            .find("/src/")
            .map_or("app/apps/web/src", |idx| &from_file[..idx + 4]);
        format!("{src_prefix}/{rest}")
    } else if spec.starts_with('.') {
        let mut parts: Vec<&str> = from_file
            .rsplit_once('/')
            .map_or(vec![], |(d, _)| d.split('/').collect());
        for seg in spec.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        parts.join("/")
    } else {
        return None;
    };
    let stem = base
        .strip_suffix(".js")
        .or_else(|| base.strip_suffix(".jsx"))
        .unwrap_or(&base);
    [
        "",
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        "/index.ts",
        "/index.tsx",
        "/index.js",
        "/index.jsx",
    ]
    .into_iter()
    .flat_map(|ext| [format!("{base}{ext}"), format!("{stem}{ext}")])
    .find(|c| all_paths.contains(c))
}

fn parse_arrow_fn_span(toks: &[WebTok], start: usize, end: usize) -> Option<(usize, usize, bool)> {
    let mut k = start;
    if k < end && tok_ident(toks, k) == Some("async") {
        k += 1;
    }
    if k >= end {
        return None;
    }
    let arrow_idx = if tok_punct(toks, k, b'(') {
        let close = matching_delim(toks, k, b'(', b')')?;
        if close >= end {
            return None;
        }
        find_arrow_after_params(toks, close + 1)?
    } else if tok_ident(toks, k).is_some()
        && matches!(toks.get(k + 1).map(|t| &t.kind), Some(WebTokKind::Arrow))
    {
        k + 1
    } else {
        return None;
    };
    if arrow_idx >= end {
        return None;
    }
    let body_start = arrow_idx + 1;
    if body_start >= end {
        return None;
    }
    if tok_punct(toks, body_start, b'{')
        && let Some(cb) = matching_delim(toks, body_start, b'{', b'}')
        && cb < end
    {
        return Some((body_start + 1, cb, true));
    }
    Some((body_start, end, false))
}

fn unwrap_hoc_arrow_span(
    toks: &[WebTok],
    start: usize,
    end: usize,
) -> Option<(usize, usize, bool)> {
    if let Some(span) = parse_arrow_fn_span(toks, start, end) {
        return Some(span);
    }
    let mut k = start;
    if tok_ident(toks, k) == Some("React") && is_member_dot(toks, k + 1) {
        k += 2;
    }
    let wrapper = tok_ident(toks, k)?;
    if !matches!(wrapper, "memo" | "forwardRef" | "useCallback") {
        return None;
    }
    let open = call_open_after_callee(toks, k)?;
    let close = matching_delim(toks, open, b'(', b')')?;
    if close >= end {
        return None;
    }
    let arg_end = find_top_level_stop(toks, open + 1, b",", false).min(close);
    if tok_ident(toks, open + 1) == Some("function")
        && let Some(ob) = find_fn_body_brace(toks, open + 2)
        && ob < arg_end
        && let Some(cb) = matching_delim(toks, ob, b'{', b'}')
        && cb < arg_end
    {
        return Some((ob + 1, cb, true));
    }
    parse_arrow_fn_span(toks, open + 1, arg_end)
}

fn find_decl_end(toks: &[WebTok], start: usize) -> usize {
    let mut d = Delims::default();
    let mut i = start;
    while i < toks.len() {
        let t = &toks[i];
        if d.is_top(false) {
            if t.is_punct(b';') {
                return i;
            }
            if i > start
                && matches!(
                    t.ident(),
                    Some("export" | "import" | "function" | "const" | "let" | "var" | "interface")
                )
                && !is_prop_access(toks, i)
                && !tok_punct(toks, i - 1, b'=')
                && !matches!(toks[i - 1].kind, WebTokKind::Arrow)
            {
                return i;
            }
        }
        d.step(t, false);
        i += 1;
    }
    toks.len()
}

fn parse_top_web_fn(toks: &[WebTok], mut k: usize) -> Option<(String, usize, usize, usize, bool)> {
    let mut is_default = false;
    if tok_ident(toks, k) == Some("export") {
        k += 1;
        if tok_ident(toks, k) == Some("default") {
            is_default = true;
            k += 1;
        }
    }
    k += usize::from(tok_ident(toks, k) == Some("async"));
    if tok_ident(toks, k) == Some("function") {
        let (name, after_name) = if let Some(n) = tok_ident(toks, k + 1) {
            (n.to_string(), k + 2)
        } else if is_default {
            ("default".to_string(), k + 1)
        } else {
            return None;
        };
        let ob = find_fn_body_brace(toks, after_name)?;
        let cb = matching_delim(toks, ob, b'{', b'}')?;
        return Some((name, ob + 1, cb, cb + 1, is_default));
    }
    if matches!(tok_ident(toks, k), Some("const" | "let")) {
        let name = tok_ident(toks, k + 1)?;
        let eq = skip_type_ann(toks, k + 2);
        if tok_punct(toks, eq, b'=') {
            let end = find_decl_end(toks, eq + 1);
            if let Some((bs, be, _)) = unwrap_hoc_arrow_span(toks, eq + 1, end) {
                let next_i = (end + usize::from(tok_punct(toks, end, b';'))).min(toks.len());
                return Some((name.into(), bs, be, next_i, is_default));
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
enum WebVal {
    Val(CapVal),
    NullableState(CapRef),
    Gate(CapRef),
    ClientGroup(String),
}

impl WebVal {
    fn into_cap(self) -> Option<CapVal> {
        match self {
            Self::Val(v) => Some(v),
            Self::NullableState(_) | Self::Gate(_) | Self::ClientGroup(_) => None,
        }
    }
}

fn web_scope_assign(
    scopes: &mut [BTreeMap<String, Option<WebVal>>],
    name: String,
    val: Option<WebVal>,
) {
    if let Some(slot) = scopes.iter_mut().rev().find_map(|s| s.get_mut(&name)) {
        *slot = val;
    } else if let Some(top) = scopes.last_mut() {
        top.insert(name, val);
    }
}

struct WebCtx<'a> {
    tr: &'a mut Tracker,
    fns: &'a mut BTreeMap<FnKey, Vec<Site>>,
    file: String,
    owner: String,
    lex: &'a LexedFile,
    imports: &'a BTreeMap<String, FnKey>,
    ns_imports: &'a BTreeMap<String, String>,
    exports: &'a ExportGraph,
    scopes: Vec<BTreeMap<String, Option<WebVal>>>,
    local_handlers: BTreeSet<String>,
    is_component: bool,
    is_jsx_file: bool,
    in_query: bool,
}

impl WebCtx<'_> {
    fn hide(&self) -> Beh {
        (!self.tr.in_handler && self.is_component)
            .then_some(super::cap_guards::UnavailableUiBehavior::Hidden)
    }

    fn take_http_at(&mut self, tok: &WebTok) {
        let line = self.lex.line_of_offset(tok.offset);
        self.tr.take_http((line, tok.offset));
    }

    fn emit_web(&mut self, line: usize, name: &str) {
        let (file, sym) = if self.local_handlers.contains(name) {
            (self.file.clone(), format!("{}#{name}", self.owner))
        } else if !is_ignored_web(name) {
            self.imports
                .get(name)
                .cloned()
                .unwrap_or_else(|| (self.file.clone(), name.into()))
        } else {
            return;
        };
        self.tr.emit(line, CallTarget::Fn(file, sym, false));
    }

    fn emit_ns_web(&mut self, line: usize, ns: &str, member: &str) {
        if let Some(target_file) = self.ns_imports.get(ns) {
            let (res_file, res_sym) = self.exports.resolve(target_file, member);
            self.tr.emit(line, CallTarget::Fn(res_file, res_sym, false));
        }
    }

    fn scan_claimed(&mut self, claims: Vec<Claim>, toks: &[WebTok]) {
        let s = self.tr.push(claims);
        self.scan_block_or_expr(toks, false);
        self.tr.active.truncate(s);
    }

    fn scan_block_or_expr(&mut self, toks: &[WebTok], is_root: bool) {
        if !self.try_cond_expr(toks) {
            self.scan_block(toks, is_root);
        }
    }

    fn eval_cap(&self, expr: &[WebTok]) -> Option<CapVal> {
        self.eval_web(expr).and_then(WebVal::into_cap)
    }

    fn eval_web(&self, expr: &[WebTok]) -> Option<WebVal> {
        let toks = strip_outer_parens_and_ts(expr);
        if toks.is_empty() {
            return None;
        }
        if let Some((lhs, rhs)) = split_logical_last(toks, b'|') {
            return CapVal::comb(true, self.eval_cap(lhs), self.eval_cap(rhs)).map(WebVal::Val);
        }
        if let Some((lhs, rhs)) = split_logical_last(toks, b'&') {
            return CapVal::comb(false, self.eval_cap(lhs), self.eval_cap(rhs)).map(WebVal::Val);
        }
        if let Some((lhs, rhs, eq)) = split_equality(toks) {
            if let Some(val) = self.eval_state_eq(lhs, rhs, eq) {
                return Some(WebVal::Val(val));
            }
            if let Some(val) = self.eval_bool_eq(lhs, rhs, eq) {
                return Some(WebVal::Val(val));
            }
            return None;
        }
        if tok_punct(toks, 0, b'!') {
            return CapVal::not(self.eval_cap(&toks[1..])).map(WebVal::Val);
        }
        if tok_ident(toks, 0) == Some("Boolean")
            && let Some(open) = call_open_after_callee(toks, 0)
            && matching_delim(toks, open, b'(', b')') == Some(toks.len() - 1)
        {
            return self
                .eval_cap(&toks[open + 1..toks.len() - 1])
                .map(WebVal::Val);
        }
        if toks.len() == 3
            && is_member_dot(toks, 1)
            && tok_ident(toks, 2) == Some("ok")
            && let Some(WebVal::Gate(cap)) = self.eval_web(&toks[..1])
        {
            return Some(WebVal::Val(CapVal::single(cap, true)));
        }
        if toks.len() == 4
            && tok_ident(toks, 0) == Some("useRecallGate")
            && !self
                .scopes
                .iter()
                .any(|scope| scope.contains_key("useRecallGate"))
            && tok_punct(toks, 1, b'(')
            && tok_punct(toks, 3, b')')
            && let Some(file) = self
                .imports
                .get("useRecallGate")
                .map_or(Some(&self.file), |(file, sym)| {
                    (sym == "useRecallGate").then_some(file)
                })
            && ["useRecallGate", "recallGate"].iter().all(|name| {
                self.exports
                    .recall_checks
                    .contains(&(file.clone(), (*name).into()))
            })
            && let Some(id) = str_lit(&toks[2..3])
        {
            return Some(WebVal::Gate(CapRef::Wire(id)));
        }
        if let Some(val) = match_ts_cap_expr(toks) {
            return Some(val);
        }
        if toks.len() >= 3
            && is_prop_access(toks, toks.len() - 1)
            && let Some(group) = tok_ident(toks, toks.len() - 1)
        {
            return Some(WebVal::ClientGroup(group.into()));
        }
        if toks.len() == 1
            && let Some(id) = tok_ident(toks, 0)
        {
            return self
                .scopes
                .iter()
                .rev()
                .find_map(|s| s.get(id).cloned())
                .flatten();
        }
        None
    }

    fn eval_state_eq(&self, lhs: &[WebTok], rhs: &[WebTok], eq: bool) -> Option<CapVal> {
        let (e, l) = if str_lit(lhs).is_some() {
            (rhs, lhs)
        } else {
            (lhs, rhs)
        };
        let es = strip_outer_parens_and_ts(e);
        if es.len() >= 2
            && tok_ident(es, es.len() - 1) == Some("state")
            && is_member_dot(es, es.len() - 2)
            && let Some(lit) = str_lit(l)
            && matches!(lit.as_str(), "available" | "unavailable")
        {
            let is_opt_chain = matches!(es[es.len() - 2].kind, WebTokKind::OptChain);
            let recv = self.eval_web(&es[..es.len() - 2])?;
            let (cap, nullable) = match recv {
                WebVal::Val(CapVal::State(cap)) => (cap, is_opt_chain),
                WebVal::NullableState(cap) => (cap, true),
                _ => return None,
            };
            if nullable && lit == "unavailable" {
                return None;
            }
            return Some(CapVal::single(cap, (lit == "available") == eq));
        }
        None
    }

    fn eval_bool_eq(&self, lhs: &[WebTok], rhs: &[WebTok], eq: bool) -> Option<CapVal> {
        let (e, b) = if let Some(b) = bool_lit(lhs) {
            (rhs, b)
        } else if let Some(b) = bool_lit(rhs) {
            (lhs, b)
        } else {
            return None;
        };
        let v = self.eval_cap(e)?;
        if matches!(v, CapVal::State(_)) {
            return None;
        }
        if b == eq {
            Some(v)
        } else {
            CapVal::not(Some(v))
        }
    }

    fn is_query_import(&self, name: &str) -> bool {
        self.imports
            .get(name)
            .is_some_and(|(module, sym)| module == "@tanstack/react-query" && sym == name)
            && !self.scopes.iter().any(|scope| scope.contains_key(name))
    }

    fn scan_query(&mut self, toks: &[WebTok]) -> Option<usize> {
        if self.tr.in_handler
            || !self.in_query
            || !self.is_query_import("skipToken")
            || !tok_punct(toks, 1, b':')
        {
            return None;
        }
        let end = find_top_level_stop(toks, 2, b",", false);
        let expr = &toks[2..end];
        let (q, c) = find_top_level_ternary(expr)?;
        if c + 2 != expr.len()
            || tok_ident(expr, c + 1) != Some("skipToken")
            || parse_arrow_fn_span(expr, q + 1, c).is_none()
        {
            return None;
        }
        let guard = self.eval_cap(&expr[..q])?;
        self.scan_block(&expr[..q], true);
        let (active, _) = CapVal::claims(
            Some(guard),
            Some(super::cap_guards::UnavailableUiBehavior::Disabled),
        );
        self.scan_claimed(active, &expr[q + 1..c]);
        Some(end)
    }

    fn scan_block(&mut self, toks: &[WebTok], is_root: bool) {
        if !is_root {
            self.scopes.push(BTreeMap::new());
        }
        let saved = self.tr.active.len();
        let mut i = 0usize;
        while i < toks.len() {
            self.take_http_at(&toks[i]);
            if matches!(tok_ident(toks, i), Some("const" | "let" | "var"))
                && !is_prop_access(toks, i)
                && let Some(n) = self.try_var_decl(toks, i)
            {
                i = n;
            } else if tok_ident(toks, i) == Some("queryFn")
                && let Some(n) = self.scan_query(&toks[i..])
            {
                i += n;
            } else if tok_ident(toks, i) == Some("return") && !is_prop_access(toks, i) {
                let end = find_stmt_end(toks, i + 1);
                self.scan_block_or_expr(&toks[i + 1..end], false);
                i = (end + usize::from(tok_punct(toks, end, b';'))).min(toks.len());
            } else if tok_ident(toks, i) == Some("function")
                && !is_prop_access(toks, i)
                && !self.tr.in_handler
                && let Some(name) = tok_ident(toks, i + 1)
                && let Some(ob) = find_fn_body_brace(toks, i + 2)
                && let Some(cb) = matching_delim(toks, ob, b'{', b'}')
            {
                self.scan_local(name, &toks[ob + 1..cb]);
                i = cb + 1;
            } else if tok_ident(toks, i) == Some("if")
                && !is_prop_access(toks, i)
                && tok_punct(toks, i + 1, b'(')
                && let Some(cc) = matching_delim(toks, i + 1, b'(', b')')
            {
                i = self.scan_if(toks, i + 2, cc);
            } else if self.is_jsx_file
                && is_jsx_start(toks, i)
                && let Some(n) = self.try_jsx(toks, i)
            {
                i = n;
            } else if tok_punct(toks, i, b'{')
                && let Some(close) = matching_delim(toks, i, b'{', b'}')
            {
                self.scan_block_or_expr(&toks[i + 1..close], false);
                i = close + 1;
            } else if let Some(name) = tok_ident(toks, i)
                && !is_prop_access(toks, i)
                && tok_punct(toks, i + 1, b'=')
                && !tok_punct(toks, i + 2, b'=')
            {
                let end = find_stmt_end(toks, i + 2);
                let rhs = &toks[i + 2..end];
                let val = self.eval_web(rhs);
                self.scan_block_or_expr(rhs, false);
                web_scope_assign(&mut self.scopes, name.into(), val);
                i = (end + usize::from(tok_punct(toks, end, b';'))).min(toks.len());
            } else if let Some(receiver) = tok_ident(toks, i)
                && is_member_dot(toks, i + 1)
                && let Some(member) = tok_ident(toks, i + 2)
                && let Some(group) = if is_prop_access(toks, i) {
                    Some(receiver.to_string())
                } else if let Some(WebVal::ClientGroup(group)) = self.eval_web(&toks[i..i + 1]) {
                    Some(group)
                } else {
                    None
                }
            {
                let line = self.lex.line_of_offset(toks[i].offset);
                let target =
                    CallTarget::Fn("<http-client>".into(), format!("{group}.{member}"), false);
                if call_open_after_callee(toks, i + 2).is_some() {
                    self.tr.emit(line, target);
                } else {
                    add_sites(
                        self.fns,
                        &self.file,
                        format!("<detached@{}>", toks[i].offset),
                        vec![(line, target, vec![])],
                    );
                }
                i += 1;
            } else if let Some(ns) = tok_ident(toks, i)
                && !is_prop_access(toks, i)
                && is_member_dot(toks, i + 1)
                && let Some(member) = tok_ident(toks, i + 2)
                && let Some(open) = call_open_after_callee(toks, i + 2)
                && let Some(close) = matching_delim(toks, open, b'(', b')')
            {
                self.take_http_at(&toks[i + 2]);
                let line = self.lex.line_of_offset(toks[i].offset);
                self.emit_ns_web(line, ns, member);
                self.scan_block(&toks[open + 1..close], true);
                i = close + 1;
            } else if let Some(name) = tok_ident(toks, i)
                && !is_prop_access(toks, i)
                && let Some(open) = call_open_after_callee(toks, i)
                && let Some(close) = matching_delim(toks, open, b'(', b')')
            {
                let line = self.lex.line_of_offset(toks[i].offset);
                self.emit_web(line, name);
                let outer_query = self.in_query;
                if matches!(name, "useQuery" | "useQueries") && self.is_query_import(name) {
                    self.in_query = true;
                }
                self.scan_block(&toks[open + 1..close], true);
                self.in_query = outer_query;
                i = close + 1;
            } else {
                i += 1;
            }
        }
        self.tr.active.truncate(saved);
        if !is_root && self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn scan_local(&mut self, name: &str, body: &[WebTok]) {
        self.local_handlers.insert(name.into());
        let prev = self.tr.start_sub();
        self.scan_block_or_expr(body, false);
        let sub_sites = self.tr.end_sub(prev);
        add_sites(
            self.fns,
            &self.file,
            format!("{}#{name}", self.owner),
            sub_sites,
        );
    }

    fn scan_if(&mut self, toks: &[WebTok], cond_start: usize, cond_close: usize) -> usize {
        let cond = &toks[cond_start..cond_close];
        self.scan_block(cond, true);
        let (then_s, after_then) = stmt_slice(toks, cond_close + 1);
        let has_else = tok_ident(toks, after_then) == Some("else");
        let (tc, ec) = CapVal::claims(self.eval_cap(cond), self.hide());
        self.scan_claimed(tc, then_s);
        if has_else {
            let (else_s, after_else) = stmt_slice(toks, after_then + 1);
            self.scan_claimed(ec, else_s);
            return after_else;
        }
        if block_always_exits(then_s) {
            self.tr.active.extend(ec);
        }
        after_then
    }

    fn try_var_decl(&mut self, toks: &[WebTok], i: usize) -> Option<usize> {
        if tok_punct(toks, i + 1, b'{') || tok_punct(toks, i + 1, b'[') {
            let close_ch = if tok_punct(toks, i + 1, b'{') {
                b'}'
            } else {
                b']'
            };
            let close = matching_delim(
                toks,
                i + 1,
                if close_ch == b'}' { b'{' } else { b'[' },
                close_ch,
            )?;
            let eq = skip_type_ann(toks, close + 1);
            if !tok_punct(toks, eq, b'=') {
                return None;
            }
            let stmt_end = find_stmt_end(toks, eq + 1);
            self.scan_block_or_expr(&toks[eq + 1..stmt_end], false);
            if let Some(top) = self.scopes.last_mut() {
                for t in &toks[i + 2..close] {
                    if let Some(id) = t.ident() {
                        top.insert(id.into(), None);
                    }
                }
            }
            return Some((stmt_end + usize::from(tok_punct(toks, stmt_end, b';'))).min(toks.len()));
        }
        let name = tok_ident(toks, i + 1)?;
        let eq = skip_type_ann(toks, i + 2);
        if !tok_punct(toks, eq, b'=') {
            return None;
        }
        let stmt_end = find_stmt_end(toks, eq + 1);
        if !self.tr.in_handler
            && let Some((bs, be, _)) = unwrap_hoc_arrow_span(toks, eq + 1, stmt_end)
        {
            if let Some(top) = self.scopes.last_mut() {
                top.insert(name.into(), None);
            }
            self.scan_local(name, &toks[bs..be]);
            return Some((stmt_end + usize::from(tok_punct(toks, stmt_end, b';'))).min(toks.len()));
        }
        let rhs = &toks[eq + 1..stmt_end];
        let val = self.eval_web(rhs);
        self.scan_block_or_expr(rhs, false);
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.into(), val);
        }
        Some((stmt_end + usize::from(tok_punct(toks, stmt_end, b';'))).min(toks.len()))
    }

    fn try_cond_expr(&mut self, inner: &[WebTok]) -> bool {
        let (inner, hide) = (strip_outer_parens_and_ts(inner), self.hide());
        if let Some((q, c)) = find_top_level_ternary(inner) {
            let cond = &inner[..q];
            if let Some(val) = self.eval_cap(cond) {
                self.scan_block(cond, true);
                let (tc, fc) = CapVal::claims(Some(val), hide);
                self.scan_claimed(tc, &inner[q + 1..c]);
                self.scan_claimed(fc, &inner[c + 1..]);
                return true;
            }
        }
        if let Some((lhs, rhs)) = split_logical_last(inner, b'|') {
            let (_, fc) = CapVal::claims(self.eval_cap(lhs), hide);
            if !fc.is_empty() {
                self.scan_block_or_expr(lhs, true);
                self.scan_claimed(fc, rhs);
                return true;
            }
        }
        if let Some((lhs, rhs)) = split_logical_last(inner, b'&') {
            let (tc, _) = CapVal::claims(self.eval_cap(lhs), hide);
            if !tc.is_empty() {
                self.scan_block_or_expr(lhs, true);
                self.scan_claimed(tc, rhs);
                return true;
            }
        }
        false
    }

    fn try_jsx(&mut self, toks: &[WebTok], lt_idx: usize) -> Option<usize> {
        if tok_punct(toks, lt_idx + 1, b'>') {
            return Some(lt_idx + 2);
        }
        let tag = tok_ident(toks, lt_idx + 1)?;
        let line = self.lex.line_of_offset(toks[lt_idx + 1].offset);
        let mut idx = lt_idx + 2;
        let mut ns_member: Option<&str> = None;
        if is_member_dot(toks, idx)
            && let Some(m) = tok_ident(toks, idx + 1)
        {
            ns_member = Some(m);
            idx += 2;
        }
        if let Some(member) = ns_member {
            if member
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
            {
                self.emit_ns_web(line, tag, member);
            }
        } else if tag.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            self.emit_web(line, tag);
        }

        let (mut dis, mut handlers, mut other_exprs) = (Vec::new(), Vec::new(), Vec::new());
        while idx < toks.len() && !tok_punct(toks, idx, b'>') {
            if tok_punct(toks, idx, b'/') && tok_punct(toks, idx + 1, b'>') {
                idx += 1;
                break;
            }
            if tok_punct(toks, idx, b';') {
                return None;
            }
            if let Some((attr, next_idx)) = parse_jsx_attr_name(toks, idx)
                && tok_punct(toks, next_idx, b'=')
                && tok_punct(toks, next_idx + 1, b'{')
            {
                let close = matching_delim(toks, next_idx + 1, b'{', b'}')?;
                let val = &toks[next_idx + 2..close];
                if attr == "disabled" || attr == "aria-disabled" {
                    dis.extend(disabled_claims(&attr, self.eval_cap(val)));
                    other_exprs.push(val);
                } else if is_event_prop(&attr) {
                    handlers.push(val);
                } else {
                    other_exprs.push(val);
                }
                idx = close + 1;
                continue;
            }
            if tok_punct(toks, idx, b'{')
                && let Some(close) = matching_delim(toks, idx, b'{', b'}')
            {
                other_exprs.push(&toks[idx + 1..close]);
                idx = close + 1;
                continue;
            }
            idx += 1;
        }
        let end_idx = (idx + 1).min(toks.len());
        for val in other_exprs {
            self.scan_block_or_expr(val, true);
        }
        let prev_h = std::mem::replace(&mut self.tr.in_handler, true);
        let saved = self.tr.push(dis);
        for val in handlers {
            let trimmed = strip_outer_parens_and_ts(val);
            if trimmed.len() == 1
                && let Some(h) = tok_ident(trimmed, 0)
            {
                self.emit_web(self.lex.line_of_offset(trimmed[0].offset), h);
            } else if trimmed.len() == 3
                && let Some(ns) = tok_ident(trimmed, 0)
                && is_member_dot(trimmed, 1)
                && let Some(member) = tok_ident(trimmed, 2)
            {
                self.emit_ns_web(self.lex.line_of_offset(trimmed[0].offset), ns, member);
            } else {
                self.scan_block_or_expr(val, true);
            }
        }
        self.tr.active.truncate(saved);
        self.tr.in_handler = prev_h;
        Some(end_idx)
    }
}

fn parse_jsx_attr_name(toks: &[WebTok], idx: usize) -> Option<(String, usize)> {
    let first = tok_ident(toks, idx)?;
    let mut name = first.to_string();
    let mut k = idx + 1;
    while tok_punct(toks, k, b'-')
        && let Some(seg) = tok_ident(toks, k + 1)
    {
        name.push('-');
        name.push_str(seg);
        k += 2;
    }
    Some((name, k))
}

fn is_event_prop(attr: &str) -> bool {
    attr.starts_with("on") && attr.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase)
}

fn match_ts_cap_expr(toks: &[WebTok]) -> Option<WebVal> {
    if let Some(callee) = tok_ident(toks, 0)
        && let Some(open) = call_open_after_callee(toks, 0)
        && matching_delim(toks, open, b'(', b')') == Some(toks.len() - 1)
    {
        let args = split_top_level(&toks[open + 1..toks.len() - 1], b',', false);
        let cap_id = args.get(1).and_then(|t| str_lit(t)).or_else(|| {
            (args.len() == 1)
                .then(|| args.first().and_then(|t| str_lit(t)))
                .flatten()
        });
        if let Some(cap_id) = cap_id {
            match callee {
                "capabilityState" => return Some(WebVal::Val(CapVal::State(CapRef::Wire(cap_id)))),
                "isCapabilityAvailable" | "hasCapability" => {
                    return Some(WebVal::Val(CapVal::single(CapRef::Wire(cap_id), true)));
                }
                _ => {}
            }
        }
    }
    let ip = toks.iter().position(|t| t.is_ident("items"))?;
    if ip >= 2
        && toks[..ip]
            .iter()
            .any(|t| matches!(t.ident(), Some("capabilities" | "caps")))
    {
        let mut k = ip + 1;
        if matches!(toks.get(k).map(|t| &t.kind), Some(WebTokKind::OptChain)) {
            k += 1;
        }
        if tok_punct(toks, k, b'[')
            && let Some(close) = matching_delim(toks, k, b'[', b']')
            && close + 1 == toks.len()
        {
            return str_lit(&toks[k + 1..close]).map(|w| WebVal::NullableState(CapRef::Wire(w)));
        }
    }
    None
}

fn split_logical_last(toks: &[WebTok], ch: u8) -> Option<(&[WebTok], &[WebTok])> {
    let mut d = Delims::default();
    let mut found = None;
    let mut i = 0usize;
    while i < toks.len() {
        if d.is_top(false) && toks[i].is_punct(ch) && tok_punct(toks, i + 1, ch) {
            found = Some((&toks[..i], &toks[i + 2..]));
            i += 2;
            continue;
        }
        d.step(&toks[i], false);
        i += 1;
    }
    found
}

fn split_equality(toks: &[WebTok]) -> Option<(&[WebTok], &[WebTok], bool)> {
    let mut d = Delims::default();
    for (i, t) in toks.iter().enumerate() {
        if d.is_top(false)
            && (t.is_punct(b'=') || t.is_punct(b'!'))
            && tok_punct(toks, i + 1, b'=')
            && (i == 0
                || !matches!(
                    toks[i - 1].kind,
                    WebTokKind::Punct(b'<' | b'>' | b'=' | b'!')
                ))
        {
            let width = 2 + usize::from(tok_punct(toks, i + 2, b'='));
            return Some((&toks[..i], &toks[i + width..], t.is_punct(b'=')));
        }
        d.step(t, false);
    }
    None
}

fn str_lit(toks: &[WebTok]) -> Option<String> {
    match strip_outer_parens_and_ts(toks) {
        [t] => match &t.kind {
            WebTokKind::Str(s) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn bool_lit(toks: &[WebTok]) -> Option<bool> {
    match strip_outer_parens_and_ts(toks) {
        [t] => match t.ident() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn block_always_exits(toks: &[WebTok]) -> bool {
    let mut i = 0usize;
    while i < toks.len() {
        let t = &toks[i];
        if !is_prop_access(toks, i) {
            if matches!(t.ident(), Some("return" | "throw")) {
                return true;
            }
            if t.is_ident("if")
                && tok_punct(toks, i + 1, b'(')
                && let Some(cc) = matching_delim(toks, i + 1, b'(', b')')
            {
                let (then_s, after_then) = stmt_slice(toks, cc + 1);
                if tok_ident(toks, after_then) == Some("else") {
                    let (else_s, after_else) = stmt_slice(toks, after_then + 1);
                    if block_always_exits(then_s) && block_always_exits(else_s) {
                        return true;
                    }
                    i = after_else;
                    continue;
                }
                i = after_then;
                continue;
            }
            if matches!(t.ident(), Some("for" | "while"))
                && tok_punct(toks, i + 1, b'(')
                && let Some(cc) = matching_delim(toks, i + 1, b'(', b')')
            {
                let (_, after_body) = stmt_slice(toks, cc + 1);
                i = after_body;
                continue;
            }
            if t.is_ident("function")
                && let Some(ob) = find_fn_body_brace(toks, i + 1)
                && let Some(cb) = matching_delim(toks, ob, b'{', b'}')
            {
                i = cb + 1;
                continue;
            }
        }
        if tok_punct(toks, i, b'{')
            && let Some(cb) = matching_delim(toks, i, b'{', b'}')
        {
            let standalone_block =
                i == 0 || tok_punct(toks, i - 1, b';') || tok_punct(toks, i - 1, b'}');
            if standalone_block && block_always_exits(&toks[i + 1..cb]) {
                return true;
            }
            i = cb + 1;
            continue;
        }
        if tok_punct(toks, i, b'(')
            && let Some(cp) = matching_delim(toks, i, b'(', b')')
        {
            i = cp + 1;
            continue;
        }
        if tok_punct(toks, i, b'[')
            && let Some(cb) = matching_delim(toks, i, b'[', b']')
        {
            i = cb + 1;
            continue;
        }
        i += 1;
    }
    false
}

fn find_stmt_end(toks: &[WebTok], start: usize) -> usize {
    let mut d = Delims::default();
    let mut i = start;
    while i < toks.len() {
        let t = &toks[i];
        if d.is_top(false) {
            if t.is_punct(b';') {
                return i;
            }
            if i > start
                && matches!(
                    t.ident(),
                    Some("const" | "let" | "var" | "if" | "return" | "function" | "for" | "while")
                )
                && !is_prop_access(toks, i)
                && !tok_punct(toks, i - 1, b'=')
                && !matches!(toks[i - 1].kind, WebTokKind::Arrow)
            {
                return i;
            }
        }
        d.step(t, false);
        i += 1;
    }
    toks.len()
}

fn stmt_slice(toks: &[WebTok], start: usize) -> (&[WebTok], usize) {
    if tok_punct(toks, start, b'{')
        && let Some(close) = matching_delim(toks, start, b'{', b'}')
    {
        return (&toks[start + 1..close], close + 1);
    }
    let end = find_stmt_end(toks, start);
    (
        &toks[start..end],
        (end + usize::from(tok_punct(toks, end, b';'))).min(toks.len()),
    )
}

fn is_ignored_web(name: &str) -> bool {
    "fetch|createFetcher|capabilityState|isCapabilityAvailable|hasCapability|useState|useEffect|useMemo|useCallback|useRef|encodeURIComponent|Boolean|String|Number|Array|Map|Set|void|console"
        .split('|')
        .any(|s| s == name)
}
