use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use super::cap_guards::{
    Beh, CallTarget, CapRef, CapVal, Claim, FnKey, Site, Tracker, add_sites, disabled_claims,
};
use super::web_extract::{
    Delims, TemplatePart, WebFileCalls, WebTok, WebTokKind, call_open_after_callee,
    extract_web_calls_with_offsets, find_arrow_after_params, find_fn_body_brace,
    find_top_level_stop, find_top_level_ternary, is_member_dot, is_prop_access, matching_delim,
    skip_type_ann, split_top_level, strip_outer_parens_and_ts, tok_ident, tok_punct,
};
use super::{ClientHttpCall, is_skipped_web_path};
use crate::lexer::LexedFile;

type ParsedWebFile = WebFileCalls;

#[derive(Default)]
struct ExportGraph {
    default_exports: BTreeMap<String, String>,
    reexports: BTreeMap<FnKey, FnKey>,
    star_reexports: BTreeMap<String, Vec<String>>,
    defined: BTreeSet<FnKey>,
    recall_checks: BTreeSet<FnKey>,
    http_groups: BTreeMap<String, BTreeSet<String>>,
    http_client_methods: BTreeSet<String>,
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
    let entries: Vec<(&str, &str)> = files
        .iter()
        .filter(|(rel, _)| is_web_source(rel))
        .map(|(rel, src)| (rel.as_str(), src.as_str()))
        .collect();
    let extracted = super::map_parallel_bounded(&entries, &|(rel, src)| {
        let pf = extract_web_calls_with_offsets(src, rel)?;
        Ok::<_, String>(((*rel).to_string(), pf))
    })?;
    let parsed: BTreeMap<String, ParsedWebFile> = extracted.into_iter().collect();
    analyze_extracted_web_sources(files, parsed, web_fns)
}

pub(super) fn analyze_extracted_web_sources(
    files: &BTreeMap<String, String>,
    mut parsed: BTreeMap<String, WebFileCalls>,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let all_paths: BTreeSet<String> = parsed.keys().cloned().collect();
    let mut exports = ExportGraph::default();

    for (rel, pf) in &parsed {
        collect_file_exports(&pf.toks, rel, &all_paths, &mut exports);
    }

    let clients: Vec<String> = parsed
        .keys()
        .filter(|rel| rel.ends_with("/api/http-client.ts"))
        .cloned()
        .collect();
    for rel in clients {
        client_methods(&mut parsed, rel, &all_paths, &exports, web_fns);
    }
    for (file, name) in web_fns.keys() {
        if file == "<http-client>"
            && let Some((group, method)) = name.split_once('.')
        {
            if group == "$client" {
                exports.http_client_methods.insert(method.into());
            } else {
                exports
                    .http_groups
                    .entry(group.into())
                    .or_default()
                    .insert(method.into());
            }
        }
    }
    let pending: Vec<(String, WebFileCalls)> = parsed.into_iter().collect();
    let per_file = super::map_parallel_bounded(&pending, &|(rel, pf)| {
        let mut local_fns = BTreeMap::new();
        analyze_web_file(pf, &files[rel], rel, &all_paths, &exports, &mut local_fns)?;
        Ok::<_, String>(local_fns)
    })?;
    for local_fns in per_file {
        for (key, sites) in local_fns {
            web_fns.entry(key).or_default().extend(sites);
        }
    }
    Ok(())
}

fn checks_recall_gate(name: &str, signature: &[WebTok], body: &[WebTok]) -> bool {
    let expected: &[&str] = match name {
        "recallGate" => &["capabilities", "id", "connection"],
        "useRecallGate" => &["id"],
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
    let (binding, success) = match name {
        "recallGate" => {
            static PATTERNS: OnceLock<Option<(Vec<WebTok>, Vec<WebTok>)>> = OnceLock::new();
            PATTERNS.get_or_init(|| {
                let b = extract_web_calls_with_offsets(
                    r#"const state = capabilityState(capabilities, id); if (state.state === "available")"#,
                    "guard.ts",
                )
                .ok()?
                .toks;
                let s = extract_web_calls_with_offsets("return { ok: true, capability: id };", "guard.ts")
                    .ok()?
                    .toks;
                Some((b, s))
            })
        }
        "useRecallGate" => {
            static PATTERNS: OnceLock<Option<(Vec<WebTok>, Vec<WebTok>)>> = OnceLock::new();
            PATTERNS.get_or_init(|| {
                let b = extract_web_calls_with_offsets(
                    "const gate = recallGate(snapshot.capabilities, id, connection);",
                    "guard.ts",
                )
                .ok()?
                .toks;
                let s = extract_web_calls_with_offsets("return gate;", "guard.ts")
                    .ok()?
                    .toks;
                Some((b, s))
            })
        }
        _ => return false,
    }
    .as_ref()
    .map_or((None, None), |(b, s)| (Some(b.as_slice()), Some(s.as_slice())));
    let (Some(binding), Some(success)) = (binding, success) else {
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
    let Some(start) = (0..body.len()).find(|&i| starts(&body[i..], binding)) else {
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
            || !starts(&body[i..], success)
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

fn client_methods(
    parsed: &mut BTreeMap<String, ParsedWebFile>,
    client_file: String,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<(String, String, Option<String>)> =
        vec![(client_file, "createHttpClient".into(), None)];
    while let Some((file, factory, group)) = pending.pop() {
        if !seen.insert((file.clone(), factory.clone(), group.clone())) {
            continue;
        }
        let Some(pf) = parsed.get_mut(&file) else {
            continue;
        };
        let (imports, _) = parse_ts_imports(&pf.toks, &file, all_paths, exports);
        for field in returned_fields(&pf.toks, &factory) {
            if is_method_field(field) {
                if let Some(group) = &group {
                    take_method_calls(&mut pf.calls, field, group, web_fns);
                    continue;
                }
                take_method_calls(&mut pf.calls, field, "$client", web_fns);
                continue;
            }
            let (Some(name), true) = (tok_ident(field, 0), tok_punct(field, 1, b':')) else {
                continue;
            };
            if tok_punct(field, 2, b'{') {
                let Some(last) = matching_delim(field, 2, b'{', b'}') else {
                    continue;
                };
                for method in split_top_level(&field[3..last], b',', false) {
                    if is_method_field(method) {
                        take_method_calls(&mut pf.calls, method, name, web_fns);
                    }
                }
            } else if let Some(callee) = tok_ident(field, 2)
                && let Some(open) = call_open_after_callee(field, 2)
                && matching_delim(field, open, b'(', b')') == Some(field.len() - 1)
            {
                let (file, factory) = imports
                    .get(callee)
                    .cloned()
                    .unwrap_or_else(|| (file.clone(), callee.into()));
                pending.push((file, factory, Some(name.to_string())));
            }
        }
    }
}

fn returned_fields<'a>(toks: &'a [WebTok], factory: &str) -> Vec<&'a [WebTok]> {
    let mut fields = vec![];
    let mut i = 0;
    while i < toks.len() {
        let Some((name, start, end, next, _)) = parse_top_web_fn(toks, i) else {
            i += 1;
            continue;
        };
        i = next;
        if name != factory {
            continue;
        }
        let mut const_objects: BTreeMap<&str, Option<&'a [WebTok]>> = BTreeMap::new();
        for stmt in split_top_level(&toks[start..end], b';', false) {
            if tok_ident(stmt, 0) == Some("const")
                && let Some(var) = tok_ident(stmt, 1)
            {
                let eq = skip_type_ann(stmt, 2);
                let obj = (tok_punct(stmt, eq, b'=') && tok_punct(stmt, eq + 1, b'{'))
                    .then(|| matching_delim(stmt, eq + 1, b'{', b'}'))
                    .flatten()
                    .filter(|&close| close + 1 == stmt.len())
                    .map(|close| &stmt[eq + 2..close]);
                const_objects
                    .entry(var)
                    .and_modify(|slot| *slot = None)
                    .or_insert(obj);
                continue;
            }
            if tok_ident(stmt, 0) == Some("return") {
                if let Some(close) = matching_delim(stmt, 1, b'{', b'}') {
                    fields.extend(split_top_level(&stmt[2..close], b',', false));
                } else {
                    let ret = strip_outer_parens_and_ts(&stmt[1..]);
                    if ret.len() == 1
                        && let Some(var) = tok_ident(ret, 0)
                        && let Some(Some(obj)) = const_objects.get(var)
                    {
                        fields.extend(split_top_level(obj, b',', false));
                    }
                }
            }
        }
    }
    fields
}

fn is_method_field(field: &[WebTok]) -> bool {
    if tok_punct(field, 1, b':') {
        return parse_arrow_fn_span(field, 2, field.len()).is_some();
    }
    let name = usize::from(tok_ident(field, 0) == Some("async"));
    tok_ident(field, name).is_some()
        && tok_punct(field, name + 1, b'(')
        && find_fn_body_brace(field, name + 1)
            .and_then(|open| matching_delim(field, open, b'{', b'}'))
            == Some(field.len() - 1)
}

fn take_method_calls(
    calls: &mut Vec<(ClientHttpCall, usize)>,
    field: &[WebTok],
    group: &str,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) {
    let shorthand_async = !tok_punct(field, 1, b':') && tok_ident(field, 0) == Some("async");
    let Some(method) = tok_ident(field, usize::from(shorthand_async)) else {
        return;
    };
    let range = field[0].offset..=field[field.len() - 1].offset;
    calls.retain(|(c, off)| {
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

fn analyze_web_file(
    pf: &ParsedWebFile,
    src: &str,
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let is_jsx_file = rel_path.ends_with(".tsx") || rel_path.ends_with(".jsx");
    let (imports, ns_imports) = parse_ts_imports(&pf.toks, rel_path, all_paths, exports);
    let keyed_calls = pf
        .calls
        .iter()
        .cloned()
        .map(|(c, off)| {
            let line = c.line;
            (c, (line, off))
        })
        .collect();
    let mut tr = Tracker::new(keyed_calls, false);
    let mut functions = Vec::new();
    let mut module = BTreeSet::new();
    let mut i = 0usize;
    while i < pf.toks.len() {
        if let Some((name, start, end, next, _)) = parse_top_web_fn(&pf.toks, i) {
            functions.push((name, i, start, end));
            i = next;
        } else {
            module.insert(pf.toks[i].offset);
            i += 1;
        }
    }
    let unresolved = super::web_client_bindings::module_client_sites(
        src,
        rel_path,
        &module,
        &exports.http_groups,
        &exports.http_client_methods,
        &pf.lex,
    )?;
    if !unresolved.is_empty() {
        add_sites(web_fns, rel_path, "<module>".into(), unresolved);
    }
    for (fn_name, decl_start, b_start, b_close) in functions {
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
        if let Some(open) = pf.toks[decl_start..b_start]
            .iter()
            .position(|t| t.is_punct(b'('))
            && let Some(close) = matching_delim(&pf.toks[decl_start..b_start], open, b'(', b')')
        {
            ctx.scan_param_destructuring(&pf.toks[decl_start + open + 1..decl_start + close]);
        }
        ctx.scan_block_or_expr(body, true);
        let sites = std::mem::take(&mut ctx.tr.sites);
        add_sites(ctx.fns, rel_path, fn_name, sites);
    }
    let mod_sites = tr.finish();
    if !mod_sites.is_empty() {
        add_sites(web_fns, rel_path, "<module>".into(), mod_sites);
    }
    Ok(())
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
    Client,
}

impl WebVal {
    fn into_cap(self) -> Option<CapVal> {
        match self {
            Self::Val(v) => Some(v),
            Self::NullableState(_) | Self::Gate(_) | Self::ClientGroup(_) | Self::Client => None,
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
        if matches!(tok_ident(toks, 0), Some("useClient" | "useOptionalClient"))
            && let Some(open) = call_open_after_callee(toks, 0)
            && matching_delim(toks, open, b'(', b')') == Some(toks.len() - 1)
        {
            return Some(WebVal::Client);
        }
        if toks.len() >= 3
            && is_prop_access(toks, toks.len() - 1)
            && let Some(group) = tok_ident(toks, toks.len() - 1)
        {
            if matches!(group, "client" | "api") || group.ends_with("Client") {
                return Some(WebVal::Client);
            }
            return Some(WebVal::ClientGroup(group.into()));
        }
        if toks.len() == 1
            && let Some(id) = tok_ident(toks, 0)
        {
            if matches!(id, "client" | "api") || id.ends_with("Client") {
                return Some(WebVal::Client);
            }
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
        } else {
            let b = bool_lit(rhs)?;
            (lhs, b)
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
        let (q, c) = find_top_level_ternary(expr).and_then(|(q, c)| {
            if c + 2 == expr.len() && tok_ident(expr, c + 1) == Some("skipToken") {
                return Some((q, c));
            }
            let tail = expr.len().checked_sub(2)?;
            if tail <= q + 1
                || !tok_punct(expr, tail, b':')
                || tok_ident(expr, tail + 1) != Some("skipToken")
            {
                return None;
            }
            let body = &expr[q + 1..tail];
            let k = usize::from(tok_ident(body, 0) == Some("async"));
            if !tok_punct(body, k, b'(') {
                return None;
            }
            let close = matching_delim(body, k, b'(', b')')?;
            let arrow = find_arrow_after_params(body, close + 1)?;
            if !tok_punct(body, close + 1, b':')
                || has_top_level_delim(&body[close + 2..arrow], b"?:;,=")
                || !(c > q + 1 + close && c < q + 1 + arrow)
            {
                return None;
            }
            let (mut d, mut nested_q) = (Delims::default(), 0usize);
            for t in &body[arrow + 1..] {
                if d.is_top(false) {
                    if t.is_punct(b'?') {
                        nested_q += 1;
                    } else if t.is_punct(b':') {
                        if nested_q == 0 {
                            return None;
                        }
                        nested_q -= 1;
                    }
                }
                d.step(t, false);
            }
            (nested_q == 0).then_some((q, tail))
        })?;
        let (_, be, is_block) = parse_arrow_fn_span(expr, q + 1, c)?;
        if is_block && be + 1 != c {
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
                if tok_punct(toks, close + 1, b'=') && !tok_punct(toks, close + 2, b'=') {
                    let end = find_stmt_end(toks, close + 2);
                    let rhs_is_client = self.expr_is_client(&toks[close + 2..end]);
                    self.scan_destructured_pattern(&toks[i + 1..close], rhs_is_client);
                }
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
                && let Some((group, is_client_method)) = if is_prop_access(toks, i) {
                    if self.exports.http_groups.contains_key(receiver) {
                        Some((receiver.to_string(), false))
                    } else if self.exports.http_client_methods.contains(member) {
                        Some(("$client".to_string(), true))
                    } else {
                        Some((receiver.to_string(), false))
                    }
                } else if let Some(WebVal::ClientGroup(group)) = self.eval_web(&toks[i..i + 1]) {
                    if self.exports.http_groups.contains_key(&group) {
                        Some((group, false))
                    } else if self.exports.http_client_methods.contains(member) {
                        Some(("$client".to_string(), true))
                    } else {
                        Some((group, false))
                    }
                } else if (matches!(receiver, "client" | "api") || receiver.ends_with("Client"))
                    && self.exports.http_client_methods.contains(member)
                {
                    Some(("$client".to_string(), true))
                } else {
                    None
                }
            {
                let line = self.lex.line_of_offset(toks[i].offset);
                let target =
                    CallTarget::Fn("<http-client>".into(), format!("{group}.{member}"), false);
                if call_open_after_callee(toks, i + 2).is_some() {
                    self.tr.emit(line, target);
                } else if !is_client_method || !is_ignored_web(member) {
                    add_sites(
                        self.fns,
                        &self.file,
                        format!("<detached@{}>", toks[i].offset),
                        vec![(line, target, vec![])],
                    );
                }
                i += if is_client_method { 2 } else { 1 };
            } else if is_member_dot(toks, i)
                && let Some(member) = tok_ident(toks, i + 1)
                && self.exports.http_client_methods.contains(member)
                && !is_ignored_web(member)
                && !(i > 0
                    && tok_ident(toks, i - 1)
                        .is_some_and(|g| self.exports.http_groups.contains_key(g)))
            {
                let line = self.lex.line_of_offset(toks[i + 1].offset);
                let target =
                    CallTarget::Fn("<http-client>".into(), format!("$client.{member}"), false);
                if call_open_after_callee(toks, i + 1).is_some() {
                    self.tr.emit(line, target);
                } else {
                    add_sites(
                        self.fns,
                        &self.file,
                        format!("<detached@{}>", toks[i + 1].offset),
                        vec![(line, target, vec![])],
                    );
                }
                i += 2;
            } else if i > 0
                && tok_punct(toks, i, b'[')
                && can_precede_computed_member(&toks[i - 1])
                && let Some(close) = matching_delim(toks, i, b'[', b']')
            {
                let key_toks = &toks[i + 1..close];
                if let Some(member) = static_str_or_template(key_toks)
                    && self.exports.http_client_methods.contains(&member)
                    && !is_ignored_web(&member)
                {
                    let line = self.lex.line_of_offset(toks[i + 1].offset);
                    let target =
                        CallTarget::Fn("<http-client>".into(), format!("$client.{member}"), false);
                    if call_open_after_callee(toks, close).is_some() {
                        self.tr.emit(line, target);
                    } else {
                        add_sites(
                            self.fns,
                            &self.file,
                            format!("<detached@{}>", toks[i + 1].offset),
                            vec![(line, target, vec![])],
                        );
                    }
                    i = close + 1;
                } else if !is_num_lit(key_toks)
                    && !self.exports.http_client_methods.is_empty()
                    && self.preceding_expr_is_client(&toks[..i])
                {
                    let line = self.lex.line_of_offset(toks[i].offset);
                    self.emit_detached_all_client_methods(line, toks[i].offset);
                    i = close + 1;
                } else {
                    i += 1;
                }
            } else if let Some(ns) = tok_ident(toks, i)
                && !is_prop_access(toks, i)
                && self.ns_imports.contains_key(ns)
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
            if tok_punct(toks, i + 1, b'{') {
                let rhs_is_client = self.expr_is_client(&toks[eq + 1..stmt_end]);
                self.scan_destructured_pattern(&toks[i + 2..close], rhs_is_client);
            }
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

    fn emit_detached_all_client_methods(&mut self, line: usize, offset: usize) {
        let sites = self
            .exports
            .http_client_methods
            .iter()
            .filter(|m| !is_ignored_web(m))
            .map(|m| {
                (
                    line,
                    CallTarget::Fn("<http-client>".into(), format!("$client.{m}"), false),
                    vec![],
                )
            })
            .collect();
        add_sites(self.fns, &self.file, format!("<detached@{offset}>"), sites);
    }

    fn scan_param_destructuring(&mut self, params: &[WebTok]) {
        for param in split_top_level(params, b',', false) {
            if tok_punct(param, 0, b'{')
                && let Some(close) = matching_delim(param, 0, b'{', b'}')
            {
                self.scan_destructured_pattern(&param[1..close], false);
            }
        }
    }

    fn scan_destructured_pattern(&mut self, inner: &[WebTok], dynamic_is_client: bool) {
        for item in split_top_level(inner, b',', false) {
            if item.is_empty() || tok_punct(item, 0, b'.') {
                continue;
            }
            if tok_punct(item, 0, b'[')
                && let Some(cb) = matching_delim(item, 0, b'[', b']')
            {
                let line = self.lex.line_of_offset(item[0].offset);
                if let Some(key) = static_str_or_template(&item[1..cb]) {
                    if self.exports.http_client_methods.contains(&key) && !is_ignored_web(&key) {
                        add_sites(
                            self.fns,
                            &self.file,
                            format!("<detached@{}>", item[0].offset),
                            vec![(
                                line,
                                CallTarget::Fn(
                                    "<http-client>".into(),
                                    format!("$client.{key}"),
                                    false,
                                ),
                                vec![],
                            )],
                        );
                    }
                } else if dynamic_is_client {
                    self.emit_detached_all_client_methods(line, item[0].offset);
                }
                if tok_punct(item, cb + 1, b':') {
                    self.scan_nested_destructuring(&item[cb + 2..], dynamic_is_client);
                }
                continue;
            }
            let key = tok_ident(item, 0)
                .map(str::to_string)
                .or_else(|| static_str_or_template(&item[..1]));
            let nested_is_client = dynamic_is_client
                || key
                    .as_deref()
                    .is_some_and(|k| matches!(k, "client" | "api") || k.ends_with("Client"));
            if let Some(key) = key
                && self.exports.http_client_methods.contains(&key)
                && !is_ignored_web(&key)
            {
                let line = self.lex.line_of_offset(item[0].offset);
                add_sites(
                    self.fns,
                    &self.file,
                    format!("<detached@{}>", item[0].offset),
                    vec![(
                        line,
                        CallTarget::Fn("<http-client>".into(), format!("$client.{key}"), false),
                        vec![],
                    )],
                );
            }
            if tok_punct(item, 1, b':') {
                self.scan_nested_destructuring(&item[2..], nested_is_client);
            }
        }
    }

    fn scan_nested_destructuring(&mut self, rhs: &[WebTok], dynamic_is_client: bool) {
        if tok_punct(rhs, 0, b'{')
            && let Some(close) = matching_delim(rhs, 0, b'{', b'}')
        {
            self.scan_destructured_pattern(&rhs[1..close], dynamic_is_client);
        } else if tok_punct(rhs, 0, b'[')
            && let Some(close) = matching_delim(rhs, 0, b'[', b']')
        {
            for elem in split_top_level(&rhs[1..close], b',', false) {
                self.scan_nested_destructuring(elem, dynamic_is_client);
            }
        }
    }

    fn expr_is_client(&self, rhs: &[WebTok]) -> bool {
        matches!(self.eval_web(rhs), Some(WebVal::Client)) || self.preceding_expr_is_client(rhs)
    }

    fn preceding_expr_is_client(&self, prefix: &[WebTok]) -> bool {
        let mut end = prefix.len();
        while end > 0
            && matches!(
                prefix[end - 1].kind,
                WebTokKind::Punct(b'!') | WebTokKind::OptChain
            )
        {
            end -= 1;
        }
        if end == 0 {
            return false;
        }
        if let Some(id) = tok_ident(prefix, end - 1) {
            if matches!(id, "client" | "api") || id.ends_with("Client") {
                return true;
            }
            if matches!(
                self.scopes
                    .iter()
                    .rev()
                    .find_map(|s| s.get(id).cloned())
                    .flatten(),
                Some(WebVal::Client)
            ) {
                return true;
            }
        }
        if tok_punct(prefix, end - 1, b')')
            && let Some(open) = (0..end - 1).rev().find(|&j| {
                tok_punct(prefix, j, b'(') && matching_delim(prefix, j, b'(', b')') == Some(end - 1)
            })
            && open > 0
            && matches!(
                tok_ident(prefix, open - 1),
                Some("useClient" | "useOptionalClient")
            )
        {
            return true;
        }
        false
    }

    fn try_cond_expr(&mut self, inner: &[WebTok]) -> bool {
        let (inner, hide) = (strip_outer_parens_and_ts(inner), self.hide());
        if let Some((q, c)) = find_top_level_ternary(inner) {
            let cond = &inner[..q];
            if !has_top_level_delim(cond, b",;:")
                && let Some(val) = self.eval_cap(cond)
            {
                self.scan_block(cond, true);
                let (tc, fc) = CapVal::claims(Some(val), hide);
                self.scan_claimed(tc, &inner[q + 1..c]);
                self.scan_claimed(fc, &inner[c + 1..]);
                return true;
            }
        }
        if let Some((lhs, rhs)) = split_logical_last(inner, b'|')
            && !has_top_level_delim(lhs, b",;:")
        {
            let (_, fc) = CapVal::claims(self.eval_cap(lhs), hide);
            if !fc.is_empty() {
                self.scan_block_or_expr(lhs, true);
                self.scan_claimed(fc, rhs);
                return true;
            }
        }
        if let Some((lhs, rhs)) = split_logical_last(inner, b'&')
            && !has_top_level_delim(lhs, b",;:")
        {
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
                && self.ns_imports.contains_key(ns)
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

fn can_precede_computed_member(tok: &WebTok) -> bool {
    match &tok.kind {
        WebTokKind::Ident(s) => !matches!(
            s.as_str(),
            "return"
                | "const"
                | "let"
                | "var"
                | "if"
                | "else"
                | "throw"
                | "yield"
                | "await"
                | "typeof"
                | "void"
                | "delete"
                | "in"
                | "of"
                | "new"
                | "case"
                | "export"
                | "default"
        ),
        WebTokKind::Punct(b')' | b']' | b'!') | WebTokKind::OptChain => true,
        _ => false,
    }
}

fn has_top_level_delim(toks: &[WebTok], targets: &[u8]) -> bool {
    let mut d = Delims::default();
    for t in toks {
        if d.is_top(false) && targets.iter().any(|&c| t.is_punct(c)) {
            return true;
        }
        d.step(t, false);
    }
    false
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

fn static_str_or_template(toks: &[WebTok]) -> Option<String> {
    match strip_outer_parens_and_ts(toks) {
        [t] => match &t.kind {
            WebTokKind::Str(s) => Some(s.clone()),
            WebTokKind::Template(parts) if parts.len() == 1 => match &parts[0] {
                TemplatePart::Text(s) => Some(s.clone()),
                TemplatePart::Expr(_) => None,
            },
            WebTokKind::Template(parts) if parts.is_empty() => Some(String::new()),
            _ => None,
        },
        _ => None,
    }
}

fn is_num_lit(toks: &[WebTok]) -> bool {
    matches!(
        strip_outer_parens_and_ts(toks),
        [WebTok {
            kind: WebTokKind::Num,
            ..
        }]
    )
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
