use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprLit, ExprMacro, ExprMethodCall, Item, Lit, Local, Pat, Stmt};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClientHttpCall {
    pub client: String,
    pub method: String,
    pub path: String,
    pub source_file: String,
    pub line: usize,
}

pub fn collect_repo_calls(repo_root: &Path) -> Result<Vec<ClientHttpCall>, String> {
    let mut calls = Vec::new();
    let mut rust_files = Vec::new();
    collect_files_with_ext(
        &repo_root.join("experiments/desk-gpui/crates/desk-protocol/src"),
        &["rs"],
        &mut rust_files,
    )?;
    collect_files_with_ext(
        &repo_root.join("experiments/desk-gpui/crates/desk-gpui/src"),
        &["rs"],
        &mut rust_files,
    )?;
    rust_files.sort();
    for abs_path in rust_files {
        let rel = repo_relative(repo_root, &abs_path);
        if is_skipped_rust_path(&rel) {
            continue;
        }
        let src =
            fs::read_to_string(&abs_path).map_err(|err| format!("failed to read {rel}: {err}"))?;
        let extracted = extract_rust_calls(&src, &rel)?;
        calls.extend(extracted);
    }

    let mut ts_files = Vec::new();
    collect_files_with_ext(
        &repo_root.join("app/apps/web/src"),
        &["ts", "tsx"],
        &mut ts_files,
    )?;
    ts_files.sort();
    for abs_path in ts_files {
        let rel = repo_relative(repo_root, &abs_path);
        if is_skipped_web_path(&rel) {
            continue;
        }
        let src =
            fs::read_to_string(&abs_path).map_err(|err| format!("failed to read {rel}: {err}"))?;
        calls.extend(extract_web_calls(&src, &rel));
    }

    Ok(dedup_calls(calls))
}

pub fn collect_client_capability_guards(
    repo_root: &Path,
    client: &str,
) -> Result<BTreeSet<String>, String> {
    match client {
        "gpui" => {
            let mut rust_files = Vec::new();
            collect_files_with_ext(
                &repo_root.join("experiments/desk-gpui/crates/desk-gpui/src"),
                &["rs"],
                &mut rust_files,
            )?;
            rust_files.sort();
            let mut guards = BTreeSet::new();
            for abs_path in rust_files {
                let rel = repo_relative(repo_root, &abs_path);
                if is_skipped_rust_path(&rel) {
                    continue;
                }
                let src = fs::read_to_string(&abs_path)
                    .map_err(|err| format!("failed to read {rel}: {err}"))?;
                extract_gpui_guards_from_src(&src, &rel, &mut guards)?;
            }
            Ok(guards)
        }
        "web" => {
            let mut ts_files = Vec::new();
            collect_files_with_ext(
                &repo_root.join("app/apps/web/src"),
                &["ts", "tsx"],
                &mut ts_files,
            )?;
            ts_files.sort();
            let mut guards = BTreeSet::new();
            for abs_path in ts_files {
                let rel = repo_relative(repo_root, &abs_path);
                if is_skipped_web_path(&rel) {
                    continue;
                }
                let src = fs::read_to_string(&abs_path)
                    .map_err(|err| format!("failed to read {rel}: {err}"))?;
                extract_web_guards_from_src(&src, &mut guards);
            }
            Ok(guards)
        }
        _ => Ok(BTreeSet::new()),
    }
}

pub fn is_skipped_rust_path(rel: &str) -> bool {
    rel.ends_with("_tests.rs")
        || rel.ends_with("_test.rs")
        || rel.ends_with("/selftest.rs")
        || rel.contains("/tests/")
        || rel.contains("/gallery/")
}

fn is_skipped_web_path(rel: &str) -> bool {
    rel.contains("/mock/")
        || rel.contains("/generated/")
        || rel.ends_with(".test.ts")
        || rel.ends_with(".test.tsx")
        || rel.ends_with(".spec.ts")
        || rel.ends_with(".spec.tsx")
}

fn repo_relative(repo_root: &Path, abs: &Path) -> String {
    abs.strip_prefix(repo_root)
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/")
}

fn collect_files_with_ext(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let entries =
        fs::read_dir(dir).map_err(|err| format!("failed to list {}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("dir entry error in {}: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_with_ext(&path, exts, out)?;
        } else if let Some(ext) = path.extension().and_then(|s| s.to_str())
            && exts.contains(&ext)
        {
            out.push(path);
        }
    }
    Ok(())
}

fn dedup_calls(calls: Vec<ClientHttpCall>) -> Vec<ClientHttpCall> {
    let mut seen: BTreeMap<(String, String, String), ClientHttpCall> = BTreeMap::new();
    for call in calls {
        let key = (call.client.clone(), call.method.clone(), call.path.clone());
        seen.entry(key)
            .and_modify(|existing| {
                if (&call.source_file, call.line) < (&existing.source_file, existing.line) {
                    *existing = call.clone();
                }
            })
            .or_insert(call);
    }
    seen.into_values().collect()
}

pub fn normalize_api_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = if let Some(idx) = trimmed.find("/api/") {
        &trimmed[idx..]
    } else if trimmed == "/api" || trimmed == "api" {
        "/api"
    } else if trimmed.starts_with("api/") {
        return normalize_slash_path(&format!("/{trimmed}"));
    } else {
        return None;
    };
    normalize_slash_path(without_scheme)
}

pub fn normalize_web_fetcher_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = strip_query_and_fragment(trimmed);
    if clean.starts_with("/api/") || clean == "/api" {
        return normalize_slash_path(clean);
    }
    if clean.starts_with("api/") {
        return normalize_slash_path(&format!("/{clean}"));
    }
    if clean.starts_with('/') {
        return normalize_slash_path(&format!("/api{clean}"));
    }
    None
}

fn strip_query_and_fragment(s: &str) -> &str {
    let mut end = s.len();
    for ch in ['?', '#'] {
        if let Some(idx) = s.find(ch) {
            end = end.min(idx);
        }
    }
    &s[..end]
}

fn normalize_slash_path(raw: &str) -> Option<String> {
    let before_query = strip_query_and_fragment(raw).trim();
    if !before_query.starts_with("/api") {
        return None;
    }
    let replaced = replace_braced_placeholders(before_query);
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() {
            continue;
        }
        parts.push(seg);
    }
    if parts.is_empty() || parts[0] != "api" {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

fn replace_braced_placeholders(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
            i += 2;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '{' {
                    depth += 1;
                } else if chars[i] == '}' {
                    depth -= 1;
                }
                i += 1;
            }
            out.push_str("{param}");
        } else if chars[i] == '{' {
            i += 1;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '{' {
                    depth += 1;
                } else if chars[i] == '}' {
                    depth -= 1;
                }
                i += 1;
            }
            out.push_str("{param}");
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn has_test_or_cfg_test_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if attr.path().is_ident("cfg") {
            return quote_tokens(attr).contains("test");
        }
        attr.path()
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "test")
    })
}

fn quote_tokens(meta: &syn::Attribute) -> String {
    match &meta.meta {
        syn::Meta::List(list) => list.tokens.to_string(),
        _ => String::new(),
    }
}

pub fn extract_rust_calls(src: &str, source_file: &str) -> Result<Vec<ClientHttpCall>, String> {
    let file = syn::parse_file(src)
        .map_err(|err| format!("failed to parse rust file {source_file}: {err}"))?;
    let consts = collect_rust_consts(&file.items);
    let mut visitor = RustFileVisitor {
        source_file: source_file.to_string(),
        consts,
        calls: Vec::new(),
    };
    visitor.visit_file(&file);
    Ok(visitor.calls)
}

fn collect_rust_consts(items: &[Item]) -> BTreeMap<String, Vec<String>> {
    let mut map = BTreeMap::new();
    for item in items {
        if let Item::Const(ic) = item
            && !has_test_or_cfg_test_attr(&ic.attrs)
            && let Expr::Lit(ExprLit {
                lit: Lit::Str(lit), ..
            }) = ic.expr.as_ref()
        {
            map.insert(ic.ident.to_string(), vec![lit.value()]);
        }
    }
    map
}

struct RustFileVisitor {
    source_file: String,
    consts: BTreeMap<String, Vec<String>>,
    calls: Vec<ClientHttpCall>,
}

impl<'ast> Visit<'ast> for RustFileVisitor {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(item_mod) => {
                if has_test_or_cfg_test_attr(&item_mod.attrs) {
                    return;
                }
                visit::visit_item_mod(self, item_mod);
            }
            Item::Fn(item_fn) => {
                if has_test_or_cfg_test_attr(&item_fn.attrs) {
                    return;
                }
                let mut fn_visitor = RustFnVisitor::new(&self.source_file, &self.consts);
                fn_visitor.visit_block(&item_fn.block);
                self.calls.extend(fn_visitor.calls);
            }
            Item::Impl(item_impl) => {
                if has_test_or_cfg_test_attr(&item_impl.attrs) {
                    return;
                }
                for impl_item in &item_impl.items {
                    if let syn::ImplItem::Fn(method) = impl_item
                        && !has_test_or_cfg_test_attr(&method.attrs)
                    {
                        let mut fn_visitor = RustFnVisitor::new(&self.source_file, &self.consts);
                        fn_visitor.visit_block(&method.block);
                        self.calls.extend(fn_visitor.calls);
                    }
                }
            }
            _ => visit::visit_item(self, item),
        }
    }
}

struct RustFnVisitor {
    source_file: String,
    env: BTreeMap<String, Vec<String>>,
    methods_env: BTreeMap<String, Vec<String>>,
    segs_aliases: BTreeMap<String, String>,
    calls: Vec<ClientHttpCall>,
}

impl RustFnVisitor {
    fn new(source_file: &str, consts: &BTreeMap<String, Vec<String>>) -> Self {
        Self {
            source_file: source_file.to_string(),
            env: consts.clone(),
            methods_env: BTreeMap::new(),
            segs_aliases: BTreeMap::new(),
            calls: Vec::new(),
        }
    }

    fn record_call(&mut self, line: usize, methods: Vec<String>, paths: Vec<String>) {
        for method in &methods {
            for path in &paths {
                if let Some(norm) = normalize_api_path(path) {
                    self.calls.push(ClientHttpCall {
                        client: "gpui".to_string(),
                        method: method.clone(),
                        path: norm,
                        source_file: self.source_file.clone(),
                        line,
                    });
                }
            }
        }
    }

    fn resolve_methods(&self, expr: &Expr) -> Vec<String> {
        match expr {
            Expr::Path(ep) => {
                let text = path_to_string(&ep.path);
                if let Some(m) = parse_rust_method_name(&text) {
                    return vec![m.to_string()];
                }
                if let Some(ident) = ep.path.get_ident()
                    && let Some(vals) = self.methods_env.get(&ident.to_string())
                {
                    return vals.clone();
                }
                Vec::new()
            }
            Expr::If(expr_if) => {
                let mut out = self.resolve_block_tail_methods(&expr_if.then_branch);
                if let Some((_, else_branch)) = &expr_if.else_branch {
                    out.extend(self.resolve_methods(else_branch));
                }
                dedup_strings(out)
            }
            Expr::Block(block) => self.resolve_block_tail_methods(&block.block),
            Expr::Match(expr_match) => {
                let mut out = Vec::new();
                for arm in &expr_match.arms {
                    out.extend(self.resolve_methods(&arm.body));
                }
                dedup_strings(out)
            }
            Expr::Reference(r) => self.resolve_methods(&r.expr),
            Expr::Paren(p) => self.resolve_methods(&p.expr),
            Expr::MethodCall(mc) if mc.method == "clone" && mc.args.is_empty() => {
                self.resolve_methods(&mc.receiver)
            }
            _ => Vec::new(),
        }
    }

    fn resolve_block_tail_methods(&self, block: &syn::Block) -> Vec<String> {
        match block.stmts.last() {
            Some(Stmt::Expr(e, None)) => self.resolve_methods(e),
            _ => Vec::new(),
        }
    }

    fn resolve_paths(&self, expr: &Expr) -> Vec<String> {
        match expr {
            Expr::Lit(ExprLit {
                lit: Lit::Str(lit), ..
            }) => vec![lit.value()],
            Expr::Path(ep) => {
                if let Some(ident) = ep.path.get_ident()
                    && let Some(vals) = self.env.get(&ident.to_string())
                {
                    return vals.clone();
                }
                Vec::new()
            }
            Expr::Reference(r) => self.resolve_paths(&r.expr),
            Expr::Paren(p) => self.resolve_paths(&p.expr),
            Expr::Try(t) => self.resolve_paths(&t.expr),
            Expr::Macro(em) => self.resolve_macro_paths(em),
            Expr::Block(block) => self.resolve_block_tail_paths(&block.block),
            Expr::If(expr_if) => {
                let mut out = self.resolve_block_tail_paths(&expr_if.then_branch);
                if let Some((_, else_expr)) = &expr_if.else_branch {
                    out.extend(self.resolve_paths(else_expr));
                }
                dedup_strings(out)
            }
            Expr::Match(expr_match) => {
                let scrutinee_ident = match expr_match.expr.as_ref() {
                    Expr::Path(ep) => ep.path.get_ident().map(|i| i.to_string()),
                    _ => None,
                };
                let mut out = Vec::new();
                for arm in &expr_match.arms {
                    let body_returns_scrutinee = scrutinee_ident.as_ref().is_some_and(|sid| {
                        matches!(
                            arm.body.as_ref(),
                            Expr::Path(ep) if ep.path.is_ident(sid)
                        )
                    });
                    if body_returns_scrutinee {
                        collect_pat_str_literals(&arm.pat, &mut out);
                    } else {
                        out.extend(self.resolve_paths(&arm.body));
                    }
                }
                dedup_strings(out)
            }
            Expr::MethodCall(mc) => self.resolve_method_call_paths(mc),
            Expr::Call(ec) => self.resolve_fn_call_paths(ec),
            _ => Vec::new(),
        }
    }

    fn resolve_block_tail_paths(&self, block: &syn::Block) -> Vec<String> {
        match block.stmts.last() {
            Some(Stmt::Expr(expr, None)) => self.resolve_paths(expr),
            _ => Vec::new(),
        }
    }

    fn resolve_macro_paths(&self, em: &ExprMacro) -> Vec<String> {
        if !em.mac.path.is_ident("format") {
            return Vec::new();
        }
        let Ok(args) = em
            .mac
            .parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated)
        else {
            return Vec::new();
        };
        let Some(Expr::Lit(ExprLit {
            lit: Lit::Str(fmt_lit),
            ..
        })) = args.first()
        else {
            return Vec::new();
        };
        let fmt_str = fmt_lit.value();
        let positional: Vec<&Expr> = args.iter().skip(1).collect();
        let expanded = self.expand_format_string(&fmt_str, &positional);
        dedup_strings(expanded)
    }

    fn expand_format_string(&self, fmt: &str, positional: &[&Expr]) -> Vec<String> {
        let mut results = vec![String::new()];
        let chars: Vec<char> = fmt.chars().collect();
        let mut i = 0usize;
        let mut pos_idx = 0usize;
        while i < chars.len() {
            if chars[i] == '{' {
                if i + 1 < chars.len() && chars[i + 1] == '{' {
                    append_to_all(&mut results, "{");
                    i += 2;
                    continue;
                }
                i += 1;
                let start = i;
                while i < chars.len() && chars[i] != '}' {
                    i += 1;
                }
                let inner: String = chars[start..i].iter().collect();
                if i < chars.len() {
                    i += 1;
                }
                let arg_name = inner.split(':').next().unwrap_or("").trim();
                let candidates = if arg_name.is_empty() {
                    let c = positional
                        .get(pos_idx)
                        .map(|e| self.resolve_paths(e))
                        .unwrap_or_default();
                    pos_idx += 1;
                    if c.is_empty() {
                        vec!["{param}".to_string()]
                    } else {
                        c
                    }
                } else if let Some(vals) = self.env.get(arg_name) {
                    vals.clone()
                } else {
                    vec!["{param}".to_string()]
                };
                results = cartesian_append(results, &candidates);
            } else if chars[i] == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
                append_to_all(&mut results, "}");
                i += 2;
            } else {
                let mut ch_buf = [0u8; 4];
                let s = chars[i].encode_utf8(&mut ch_buf);
                append_to_all(&mut results, s);
                i += 1;
            }
        }
        results
    }

    fn resolve_method_call_paths(&self, mc: &ExprMethodCall) -> Vec<String> {
        let name = mc.method.to_string();
        match name.as_str() {
            "http_url" | "genui_url" | "url_with_optional_project" | "join" => {
                if let Some(arg) = mc.args.first() {
                    return self.resolve_paths(arg);
                }
                Vec::new()
            }
            "session_url" => {
                let tail_vals = mc
                    .args
                    .iter()
                    .nth(1)
                    .map(|a| self.resolve_paths(a))
                    .unwrap_or_default();
                if tail_vals.is_empty() {
                    vec!["api/sessions/{param}/{param}".to_string()]
                } else {
                    tail_vals
                        .into_iter()
                        .map(|t| format!("api/sessions/{{param}}/{}", t.trim_start_matches('/')))
                        .collect()
                }
            }
            "account_url" => {
                let suffix = mc.args.iter().nth(1);
                match suffix {
                    Some(Expr::Path(p)) if p.path.is_ident("None") => {
                        vec!["api/provider-accounts/{param}".to_string()]
                    }
                    Some(Expr::Call(ec)) if is_some_call(ec) => {
                        let inner = ec
                            .args
                            .first()
                            .map(|a| self.resolve_paths(a))
                            .unwrap_or_default();
                        if inner.is_empty() {
                            vec!["api/provider-accounts/{param}/{param}".to_string()]
                        } else {
                            inner
                                .into_iter()
                                .map(|tail| {
                                    format!(
                                        "api/provider-accounts/{{param}}/{}",
                                        tail.trim_start_matches('/')
                                    )
                                })
                                .collect()
                        }
                    }
                    _ => vec!["api/provider-accounts/{param}".to_string()],
                }
            }
            "setup_login_url" => vec!["api/setup/login/{param}".to_string()],
            "qa_request_url" => {
                let mut base = "api/qa/requests/{param}".to_string();
                if let Some(tail_arg) = mc.args.iter().nth(1)
                    && let Some(tail_segs) = extract_str_slice_literal(tail_arg)
                {
                    for seg in tail_segs {
                        base.push('/');
                        base.push_str(&seg);
                    }
                }
                vec![base]
            }
            "browser_url" => {
                let mut base = "api/qa/browser/sessions/{param}".to_string();
                if let Some(tail_arg) = mc.args.iter().nth(1)
                    && let Some(tail_segs) = extract_str_slice_literal(tail_arg)
                {
                    for seg in tail_segs {
                        base.push('/');
                        base.push_str(&seg);
                    }
                }
                vec![base]
            }
            "mobile_url" => {
                let action_vals = mc
                    .args
                    .iter()
                    .nth(2)
                    .map(|a| self.resolve_paths(a))
                    .unwrap_or_default();
                if action_vals.is_empty() {
                    vec!["api/qa/mobile/devices/{param}/{param}/{param}".to_string()]
                } else {
                    action_vals
                        .into_iter()
                        .map(|a| {
                            format!(
                                "api/qa/mobile/devices/{{param}}/{{param}}/{}",
                                a.trim_start_matches('/')
                            )
                        })
                        .collect()
                }
            }
            "qa_browser_url" => {
                if let Some(base_arg) = mc.args.first() {
                    return self
                        .resolve_paths(base_arg)
                        .into_iter()
                        .map(|b| format!("{}/{{param}}", b.trim_end_matches('/')))
                        .collect();
                }
                Vec::new()
            }
            "bot_scoped_url" => {
                let suffix = mc.args.iter().nth(1);
                match suffix {
                    Some(Expr::Path(p)) if p.path.is_ident("None") => {
                        vec!["api/bots/{param}".to_string()]
                    }
                    Some(Expr::Call(ec)) if is_some_call(ec) => {
                        let inner = ec
                            .args
                            .first()
                            .map(|a| self.resolve_paths(a))
                            .unwrap_or_default();
                        if inner.is_empty() {
                            vec!["api/bots/{param}/{param}".to_string()]
                        } else {
                            inner
                                .into_iter()
                                .map(|tail| {
                                    format!("api/bots/{{param}}/{}", tail.trim_start_matches('/'))
                                })
                                .collect()
                        }
                    }
                    _ => vec!["api/bots/{param}".to_string()],
                }
            }
            "as_str" | "clone" | "trim" | "to_string" | "path" => self.resolve_paths(&mc.receiver),
            "as_deref" => self.resolve_paths(&mc.receiver),
            "map_err" => self.resolve_paths(&mc.receiver),
            _ => Vec::new(),
        }
    }

    fn resolve_fn_call_paths(&self, ec: &ExprCall) -> Vec<String> {
        if is_some_call(ec)
            && let Some(arg) = ec.args.first()
        {
            return self.resolve_paths(arg);
        }
        if let Expr::Path(ep) = ec.func.as_ref()
            && path_to_string(&ep.path).ends_with("Url::parse")
            && let Some(arg) = ec.args.first()
        {
            return self.resolve_paths(arg);
        }
        Vec::new()
    }

    fn check_path_segments_push(&mut self, expr: &Expr) {
        let mut pushes = Vec::new();
        let mut cursor = expr;
        loop {
            match cursor {
                Expr::Try(t) => {
                    cursor = &t.expr;
                }
                Expr::Paren(p) => {
                    cursor = &p.expr;
                }
                Expr::MethodCall(mc) => {
                    let m = mc.method.to_string();
                    if m == "push" {
                        if let Some(arg) = mc.args.first() {
                            let segs = self.resolve_paths(arg);
                            if segs.is_empty() {
                                pushes.push("{param}".to_string());
                            } else {
                                pushes.push(segs[0].clone());
                            }
                        }
                        cursor = &mc.receiver;
                        if let Expr::Path(ep) = cursor
                            && let Some(alias) = ep.path.get_ident()
                            && let Some(url_var) =
                                self.segs_aliases.get(&alias.to_string()).cloned()
                        {
                            self.append_segments_to_var(&url_var, &mut pushes);
                            return;
                        }
                    } else if m == "extend" {
                        if let Some(arg) = mc.args.first()
                            && let Expr::Reference(r) = arg
                            && let Expr::Array(arr) = r.expr.as_ref()
                        {
                            let mut arr_segs = Vec::new();
                            for elem in &arr.elems {
                                let segs = self.resolve_paths(elem);
                                if segs.is_empty() {
                                    arr_segs.push("{param}".to_string());
                                } else {
                                    arr_segs.push(segs[0].clone());
                                }
                            }
                            arr_segs.reverse();
                            pushes.extend(arr_segs);
                        }
                        cursor = &mc.receiver;
                    } else if m == "path_segments_mut"
                        || m == "map_err"
                        || m == "expect"
                        || m == "unwrap"
                    {
                        cursor = &mc.receiver;
                        if m == "path_segments_mut" {
                            if let Expr::Path(ep) = cursor
                                && let Some(ident) = ep.path.get_ident()
                            {
                                let url_var = ident.to_string();
                                self.append_segments_to_var(&url_var, &mut pushes);
                            }
                            return;
                        }
                    } else {
                        return;
                    }
                }
                _ => return,
            }
        }
    }

    fn append_segments_to_var(&mut self, url_var: &str, pushes: &mut [String]) {
        pushes.reverse();
        let suffix = pushes.join("/");
        let entry = self.env.entry(url_var.to_string()).or_default();
        for base in entry.iter_mut() {
            if !suffix.is_empty() {
                let clean_base = base.trim_end_matches('/');
                *base = format!("{clean_base}/{suffix}");
            }
        }
    }

    fn handle_let(&mut self, local: &Local) {
        let Some(init) = &local.init else {
            return;
        };
        let Some(ident) = extract_pat_ident(&local.pat) else {
            return;
        };
        if let Some(url_var) = extract_path_segments_mut_target(&init.expr) {
            self.segs_aliases.insert(ident, url_var);
            return;
        }
        if let Some((target_var, action_lits)) = extract_matches_macro_literals(&init.expr) {
            self.env.insert(target_var, action_lits);
        }
        let paths = self.resolve_paths(&init.expr);
        if !paths.is_empty() {
            self.env.insert(ident.clone(), paths);
        }
        let methods = self.resolve_methods(&init.expr);
        if !methods.is_empty() {
            self.methods_env.insert(ident, methods);
        }
    }

    fn inspect_send_call(&mut self, mc: &ExprMethodCall) {
        let method_name = mc.method.to_string();
        let line = mc.span().start().line;
        match method_name.as_str() {
            "authorized_request"
            | "authorized_stream_request"
            | "bots_send_json"
            | "network_send_json"
            | "genui_send_json"
            | "send_agent_config_url" => {
                if let (Some(m_arg), Some(u_arg)) = (mc.args.iter().next(), mc.args.iter().nth(1)) {
                    let methods = self.resolve_methods(m_arg);
                    let paths = self.resolve_paths(u_arg);
                    if !methods.is_empty() && !paths.is_empty() {
                        self.record_call(line, methods, paths);
                    }
                }
            }
            "send_agent_config_path" | "connector_send_json" => {
                if let (Some(m_arg), Some(p_arg)) = (mc.args.iter().next(), mc.args.iter().nth(1)) {
                    let methods = self.resolve_methods(m_arg);
                    let paths = self.resolve_paths(p_arg);
                    if !methods.is_empty() && !paths.is_empty() {
                        self.record_call(line, methods, paths);
                    }
                }
            }
            "send_room_request" => {
                if let (Some(m_arg), Some(room_arg), Some(tail_arg)) = (
                    mc.args.iter().next(),
                    mc.args.iter().nth(1),
                    mc.args.iter().nth(2),
                ) {
                    let methods = self.resolve_methods(m_arg);
                    let mut path = String::from("api/rooms");
                    if !matches!(room_arg, Expr::Path(p) if p.path.is_ident("None")) {
                        path.push_str("/{param}");
                    }
                    if let Some(tail_segs) = extract_str_slice_literal(tail_arg) {
                        for seg in tail_segs {
                            path.push('/');
                            path.push_str(&seg);
                        }
                    }
                    if !methods.is_empty() {
                        self.record_call(line, methods, vec![path]);
                    }
                }
            }
            "get_json" | "get_url_json" | "get_bytes" => {
                if let Some(target) = mc.args.first() {
                    let paths = self.resolve_paths(target);
                    if !paths.is_empty() {
                        self.record_call(line, vec!["GET".to_string()], paths);
                    }
                }
            }
            "post_json" | "post_url_json" => {
                if let Some(target) = mc.args.first() {
                    let paths = self.resolve_paths(target);
                    if !paths.is_empty() {
                        self.record_call(line, vec!["POST".to_string()], paths);
                    }
                }
            }
            "get" | "post" | "put" | "delete" | "patch" => {
                if mc.args.len() == 1
                    && let Some(u_arg) = mc.args.first()
                {
                    let paths = self.resolve_paths(u_arg);
                    if !paths.is_empty() {
                        self.record_call(line, vec![method_name.to_ascii_uppercase()], paths);
                    }
                }
            }
            "request" => {
                if let (Some(m_arg), Some(u_arg)) = (mc.args.iter().next(), mc.args.iter().nth(1)) {
                    let methods = self.resolve_methods(m_arg);
                    let paths = self.resolve_paths(u_arg);
                    if !methods.is_empty() && !paths.is_empty() {
                        self.record_call(line, methods, paths);
                    }
                }
            }
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for RustFnVisitor {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::Local(local) => self.handle_let(local),
            Stmt::Expr(expr, _) => self.check_path_segments_push(expr),
            _ => {}
        }
        visit::visit_stmt(self, stmt);
    }

    fn visit_expr_method_call(&mut self, mc: &'ast ExprMethodCall) {
        self.inspect_send_call(mc);
        visit::visit_expr_method_call(self, mc);
    }

    fn visit_expr_call(&mut self, ec: &'ast ExprCall) {
        if let Expr::Path(ep) = ec.func.as_ref()
            && ep
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == "get_unauthenticated_json")
            && let Some(u_arg) = ec.args.iter().nth(1)
        {
            let paths = self.resolve_paths(u_arg);
            if !paths.is_empty() {
                self.record_call(ec.span().start().line, vec!["GET".to_string()], paths);
            }
        }
        visit::visit_expr_call(self, ec);
    }
}

fn extract_path_segments_mut_target(expr: &Expr) -> Option<String> {
    let mut cursor = expr;
    loop {
        match cursor {
            Expr::Try(t) => cursor = &t.expr,
            Expr::Paren(p) => cursor = &p.expr,
            Expr::MethodCall(mc) => {
                let m = mc.method.to_string();
                if m == "path_segments_mut" {
                    if let Expr::Path(ep) = mc.receiver.as_ref() {
                        return ep.path.get_ident().map(|i| i.to_string());
                    }
                    return None;
                } else if matches!(m.as_str(), "map_err" | "expect" | "unwrap") {
                    cursor = &mc.receiver;
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

fn extract_str_slice_literal(expr: &Expr) -> Option<Vec<String>> {
    let inner = match expr {
        Expr::Reference(r) => r.expr.as_ref(),
        other => other,
    };
    let Expr::Array(arr) = inner else {
        return None;
    };
    let mut out = Vec::new();
    for elem in &arr.elems {
        match elem {
            Expr::Lit(ExprLit {
                lit: Lit::Str(lit), ..
            }) => out.push(lit.value()),
            _ => out.push("{param}".to_string()),
        }
    }
    Some(out)
}

fn is_some_call(ec: &ExprCall) -> bool {
    matches!(ec.func.as_ref(), Expr::Path(p) if p.path.is_ident("Some"))
}

fn extract_pat_ident(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(pi) => Some(pi.ident.to_string()),
        Pat::Type(pt) => extract_pat_ident(&pt.pat),
        _ => None,
    }
}

fn extract_matches_macro_literals(expr: &Expr) -> Option<(String, Vec<String>)> {
    let Expr::Macro(em) = expr else {
        return None;
    };
    if !em.mac.path.is_ident("matches") {
        return None;
    }
    struct MatchesInput {
        scrutinee: Expr,
        _comma: syn::Token![,],
        pat: Pat,
    }
    impl syn::parse::Parse for MatchesInput {
        fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
            let scrutinee = input.parse()?;
            let _comma = input.parse()?;
            let pat = Pat::parse_multi(input)?;
            Ok(Self {
                scrutinee,
                _comma,
                pat,
            })
        }
    }
    let parsed: MatchesInput = syn::parse2(em.mac.tokens.clone()).ok()?;
    let Expr::Path(ep) = parsed.scrutinee else {
        return None;
    };
    let ident = ep.path.get_ident()?.to_string();
    let mut lits = Vec::new();
    collect_pat_str_literals(&parsed.pat, &mut lits);
    let lits = dedup_strings(lits);
    if lits.is_empty() {
        return None;
    }
    Some((ident, lits))
}

fn collect_pat_str_literals(pat: &Pat, out: &mut Vec<String>) {
    match pat {
        Pat::Lit(pl) => {
            if let Lit::Str(ls) = &pl.lit {
                out.push(ls.value());
            }
        }
        Pat::Or(po) => {
            for case in &po.cases {
                collect_pat_str_literals(case, out);
            }
        }
        Pat::Paren(pp) => collect_pat_str_literals(&pp.pat, out),
        _ => {}
    }
}

fn path_to_string(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn parse_rust_method_name(text: &str) -> Option<&'static str> {
    match text {
        "Method::GET" => Some("GET"),
        "Method::POST" => Some("POST"),
        "Method::PUT" => Some("PUT"),
        "Method::DELETE" => Some("DELETE"),
        "Method::PATCH" => Some("PATCH"),
        _ => None,
    }
}

fn append_to_all(target: &mut [String], suffix: &str) {
    for item in target.iter_mut() {
        item.push_str(suffix);
    }
}

fn cartesian_append(prefixes: Vec<String>, suffixes: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(prefixes.len() * suffixes.len().max(1));
    for prefix in &prefixes {
        for suffix in suffixes {
            let mut next = prefix.clone();
            next.push_str(suffix);
            out.push(next);
        }
    }
    out
}

fn dedup_strings(items: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TsTok {
    Ident(String, usize),
    Str(String, usize),
    Template(String, usize),
    Punct(char, usize),
}

pub fn extract_web_calls(src: &str, source_file: &str) -> Vec<ClientHttpCall> {
    let tokens = tokenize_ts(src);
    let has_fetcher = uses_fetcher_api(src);
    let helper_prefixes = collect_ts_prefix_helpers(&tokens);
    let fetch_wrappers = collect_ts_fetch_wrappers(&tokens, &helper_prefixes);
    let fetcher_pass_wrappers = if has_fetcher {
        collect_ts_fetcher_pass_wrappers(&tokens)
    } else {
        BTreeSet::new()
    };
    let mut calls = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        match &tokens[i] {
            TsTok::Ident(kw, line)
                if kw == "new"
                    && i + 1 < tokens.len()
                    && matches!(&tokens[i + 1], TsTok::Ident(cls, _) if cls == "EventSource") =>
            {
                if let Some((args, next_idx)) = read_call_args(&tokens, i + 2) {
                    if let Some(url_toks) = args.first() {
                        for path in eval_ts_path_expr(url_toks, &helper_prefixes, false) {
                            if let Some(norm) = normalize_api_path(&path) {
                                calls.push(ClientHttpCall {
                                    client: "web".to_string(),
                                    method: "GET".to_string(),
                                    path: norm,
                                    source_file: source_file.to_string(),
                                    line: *line,
                                });
                            }
                        }
                    }
                    i = next_idx;
                    continue;
                }
            }
            TsTok::Ident(name, line) if name == "afOp" || name == "executeAf" => {
                if let Some((args, next_idx)) = read_call_args(&tokens, i + 1) {
                    if let Some([TsTok::Str(op, _)]) = args.first().map(|v| v.as_slice())
                        && let Some(norm) = normalize_api_path(&format!("/api/af/{op}"))
                    {
                        calls.push(ClientHttpCall {
                            client: "web".to_string(),
                            method: "POST".to_string(),
                            path: norm,
                            source_file: source_file.to_string(),
                            line: *line,
                        });
                    }
                    i = next_idx;
                    continue;
                }
            }
            TsTok::Ident(name, line) if name == "fetch" => {
                if let Some((args, next_idx)) = read_call_args(&tokens, i + 1) {
                    let inside_wrapper = fetch_wrappers
                        .values()
                        .any(|w| i >= w.body_start && i < w.body_end);
                    if !inside_wrapper && let Some(url_toks) = args.first() {
                        let methods = args
                            .get(1)
                            .map(|init| extract_fetch_methods(init))
                            .filter(|v| !v.is_empty())
                            .unwrap_or_else(|| vec!["GET".to_string()]);
                        for path in eval_ts_path_expr(url_toks, &helper_prefixes, false) {
                            if let Some(norm) = normalize_api_path(&path) {
                                for method in &methods {
                                    calls.push(ClientHttpCall {
                                        client: "web".to_string(),
                                        method: method.clone(),
                                        path: norm.clone(),
                                        source_file: source_file.to_string(),
                                        line: *line,
                                    });
                                }
                            }
                        }
                    }
                    i = next_idx;
                    continue;
                }
            }
            TsTok::Ident(name, line) if fetch_wrappers.contains_key(name) => {
                let is_dot = i > 0 && matches!(tokens[i - 1], TsTok::Punct('.', _));
                if !is_dot
                    && let Some(wrapper) = fetch_wrappers.get(name)
                    && let Some((args, next_idx)) = read_call_args(&tokens, i + 1)
                    && let Some(path_toks) = args.first()
                {
                    let methods = args
                        .get(1)
                        .map(|init| extract_fetch_methods(init))
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| vec!["GET".to_string()]);
                    for sub in eval_ts_path_expr(path_toks, &helper_prefixes, true) {
                        let combined = format!("{}{}", wrapper.prefix, sub);
                        if let Some(norm) = normalize_api_path(&combined) {
                            for method in &methods {
                                calls.push(ClientHttpCall {
                                    client: "web".to_string(),
                                    method: method.clone(),
                                    path: norm.clone(),
                                    source_file: source_file.to_string(),
                                    line: *line,
                                });
                            }
                        }
                    }
                    i = next_idx;
                    continue;
                }
            }
            TsTok::Ident(name, line) if fetcher_pass_wrappers.contains(name) => {
                let is_dot = i > 0 && matches!(tokens[i - 1], TsTok::Punct('.', _));
                if !is_dot && let Some((args, next_idx)) = read_call_args(&tokens, i + 1) {
                    extract_fetcher_call(
                        "get",
                        *line,
                        &args,
                        &helper_prefixes,
                        source_file,
                        &mut calls,
                    );
                    i = next_idx;
                    continue;
                }
            }
            TsTok::Ident(name, line) if has_fetcher && is_fetcher_fn_name(name) => {
                let is_dot = i > 0 && matches!(tokens[i - 1], TsTok::Punct('.', _));
                let dot_receiver_ok = if is_dot && i >= 2 {
                    matches!(&tokens[i - 2], TsTok::Ident(recv, _) if recv == "http")
                } else {
                    !is_dot
                };
                if dot_receiver_ok && let Some((args, next_idx)) = read_call_args(&tokens, i + 1) {
                    extract_fetcher_call(
                        name,
                        *line,
                        &args,
                        &helper_prefixes,
                        source_file,
                        &mut calls,
                    );
                    i = next_idx;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    calls
}

fn uses_fetcher_api(src: &str) -> bool {
    src.contains(": Fetcher")
        || src.contains("Fetcher")
        || src.contains("createFetcher")
        || src.contains("http.")
}

fn is_fetcher_fn_name(name: &str) -> bool {
    matches!(name, "get" | "post" | "call" | "raw")
}

fn extract_fetcher_call(
    fn_name: &str,
    line: usize,
    args: &[Vec<TsTok>],
    helpers: &BTreeMap<String, TsPrefixHelper>,
    source_file: &str,
    out: &mut Vec<ClientHttpCall>,
) {
    let (methods, path_arg_idx) = match fn_name {
        "get" => (vec!["GET".to_string()], 0usize),
        "post" => (vec!["POST".to_string()], 0usize),
        "call" | "raw" => {
            let Some(method_toks) = args.first() else {
                return;
            };
            let methods = extract_method_literals(method_toks);
            if methods.is_empty() {
                return;
            }
            (methods, 1usize)
        }
        _ => return,
    };
    let Some(path_toks) = args.get(path_arg_idx) else {
        return;
    };
    for raw_path in eval_ts_path_expr(path_toks, helpers, true) {
        if let Some(norm) = normalize_web_fetcher_path(&raw_path) {
            for method in &methods {
                out.push(ClientHttpCall {
                    client: "web".to_string(),
                    method: method.clone(),
                    path: norm.clone(),
                    source_file: source_file.to_string(),
                    line,
                });
            }
        }
    }
}

#[derive(Debug, Clone)]
struct TsPrefixHelper {
    base: Vec<String>,
    with_extra_arg: Option<Vec<String>>,
    param_count: usize,
}

#[derive(Debug, Clone)]
struct TsFetchWrapper {
    prefix: String,
    body_start: usize,
    body_end: usize,
}

fn collect_ts_prefix_helpers(tokens: &[TsTok]) -> BTreeMap<String, TsPrefixHelper> {
    let mut map = BTreeMap::new();
    let mut i = 0usize;
    while i + 3 < tokens.len() {
        if let (TsTok::Ident(kw, _), TsTok::Ident(var_name, _), TsTok::Punct('=', _)) =
            (&tokens[i], &tokens[i + 1], &tokens[i + 2])
            && kw == "const"
            && let Some((rhs_tokens, param_count)) = find_arrow_body_slice(tokens, i + 3)
            && let Some(helper) = extract_ts_prefix_expr(rhs_tokens, param_count)
        {
            map.insert(var_name.clone(), helper);
        } else if let (TsTok::Ident(kw, _), TsTok::Ident(fn_name, _)) = (&tokens[i], &tokens[i + 1])
            && kw == "function"
            && let Some(open_paren) = find_wrapper_params_start(tokens, i + 2)
            && let Some((param_count, body_start)) =
                read_fn_param_count_and_body(tokens, open_paren)
            && let Some(body_end) = find_matching_brace(tokens, body_start)
            && let Some(ret_slice) = find_single_return_slice(&tokens[body_start..body_end])
            && let Some(helper) = extract_ts_prefix_expr(ret_slice, param_count)
        {
            map.insert(fn_name.clone(), helper);
        }
        i += 1;
    }
    map
}

fn collect_ts_fetcher_pass_wrappers(tokens: &[TsTok]) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut i = 0usize;
    while i + 3 < tokens.len() {
        if let (TsTok::Ident(kw, _), TsTok::Ident(var_name, _), TsTok::Punct('=', _)) =
            (&tokens[i], &tokens[i + 1], &tokens[i + 2])
            && kw == "const"
        {
            let mut j = i + 3;
            if matches!(&tokens[j], TsTok::Ident(a, _) if a == "async") {
                j += 1;
            }
            if j < tokens.len()
                && matches!(tokens[j], TsTok::Punct('(', _))
                && let Some((first_param, body_start, body_end)) =
                    read_arrow_first_param_and_body(tokens, j)
            {
                let body = &tokens[body_start..body_end];
                let mut k = 0usize;
                while k < body.len() {
                    if let TsTok::Ident(fn_name, _) = &body[k]
                        && is_fetcher_fn_name(fn_name)
                        && let Some((args, _)) = read_call_args(body, k + 1)
                        && let Some([TsTok::Ident(arg0, _)]) = args.first().map(|v| v.as_slice())
                        && arg0 == &first_param
                    {
                        set.insert(var_name.clone());
                        break;
                    }
                    k += 1;
                }
            }
        }
        i += 1;
    }
    set
}

fn read_arrow_first_param_and_body(
    tokens: &[TsTok],
    open_paren: usize,
) -> Option<(String, usize, usize)> {
    let mut param = None;
    let mut depth = 1usize;
    let mut i = open_paren + 1;
    while i < tokens.len() && depth > 0 {
        match &tokens[i] {
            TsTok::Punct('(', _) => depth += 1,
            TsTok::Punct(')', _) => {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    break;
                }
            }
            TsTok::Ident(name, _) if param.is_none() && depth == 1 => {
                param = Some(name.clone());
            }
            _ => {}
        }
        i += 1;
    }
    if i + 2 >= tokens.len()
        || !matches!(tokens[i], TsTok::Punct('=', _))
        || !matches!(tokens[i + 1], TsTok::Punct('>', _))
    {
        return None;
    }
    let body_start = i + 2;
    if matches!(tokens[body_start], TsTok::Punct('{', _)) {
        let body_end = find_matching_brace(tokens, body_start)?;
        return param.map(|p| (p, body_start, body_end));
    }
    let mut body_end = body_start;
    while body_end < tokens.len() && !matches!(tokens[body_end], TsTok::Punct(';', _)) {
        body_end += 1;
    }
    param.map(|p| (p, body_start, body_end))
}

fn read_fn_param_count_and_body(tokens: &[TsTok], open_paren: usize) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut commas = 0usize;
    let mut non_empty = false;
    let mut i = open_paren + 1;
    while i < tokens.len() && depth > 0 {
        match &tokens[i] {
            TsTok::Punct('(', _) => depth += 1,
            TsTok::Punct(')', _) => {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    break;
                }
            }
            TsTok::Punct(',', _) if depth == 1 => commas += 1,
            _ => non_empty = true,
        }
        i += 1;
    }
    let param_count = if non_empty { commas + 1 } else { 0 };
    while i < tokens.len() {
        if matches!(tokens[i], TsTok::Punct('{', _)) {
            return Some((param_count, i));
        }
        if matches!(tokens[i], TsTok::Punct(';', _)) {
            return None;
        }
        i += 1;
    }
    None
}

fn find_single_return_slice(body: &[TsTok]) -> Option<&[TsTok]> {
    let ret_pos = body
        .iter()
        .position(|t| matches!(t, TsTok::Ident(k, _) if k == "return"))?;
    let rest = &body[ret_pos + 1..];
    let semi = rest
        .iter()
        .position(|t| matches!(t, TsTok::Punct(';', _)))
        .unwrap_or(rest.len());
    Some(&rest[..semi])
}

fn find_arrow_body_slice(tokens: &[TsTok], idx: usize) -> Option<(&[TsTok], usize)> {
    if idx >= tokens.len() {
        return None;
    }
    if matches!(tokens[idx], TsTok::Str(_, _) | TsTok::Template(_, _)) {
        return Some((&tokens[idx..idx + 1], 0));
    }
    if matches!(tokens[idx], TsTok::Punct('(', _)) {
        let mut depth = 1usize;
        let mut j = idx + 1;
        let mut commas = 0usize;
        let mut non_empty = false;
        while j < tokens.len() && depth > 0 {
            match tokens[j] {
                TsTok::Punct('(', _) => depth += 1,
                TsTok::Punct(')', _) => depth -= 1,
                TsTok::Punct(',', _) if depth == 1 => commas += 1,
                _ => non_empty = true,
            }
            j += 1;
        }
        let param_count = if non_empty { commas + 1 } else { 0 };
        if j + 1 < tokens.len()
            && matches!(tokens[j], TsTok::Punct('=', _))
            && matches!(tokens[j + 1], TsTok::Punct('>', _))
        {
            let body_start = j + 2;
            if body_start < tokens.len() && matches!(tokens[body_start], TsTok::Punct('{', _)) {
                return None;
            }
            let mut end = body_start;
            let mut p = 0usize;
            let mut br = 0usize;
            while end < tokens.len() {
                match tokens[end] {
                    TsTok::Punct('(', _) => p += 1,
                    TsTok::Punct(')', _) => {
                        if p == 0 {
                            break;
                        }
                        p -= 1;
                    }
                    TsTok::Punct('{', _) => br += 1,
                    TsTok::Punct('}', _) => {
                        if br == 0 {
                            break;
                        }
                        br -= 1;
                    }
                    TsTok::Punct(';', _) if p == 0 && br == 0 => break,
                    TsTok::Punct(',', _) if p == 0 && br == 0 => break,
                    _ => {}
                }
                end += 1;
            }
            if end > body_start {
                return Some((&tokens[body_start..end], param_count));
            }
        }
    }
    None
}

fn extract_ts_prefix_expr(rhs: &[TsTok], param_count: usize) -> Option<TsPrefixHelper> {
    if rhs.len() == 1 {
        return extract_ts_prefix_rhs(&rhs[0], param_count);
    }
    let mut depth = 0usize;
    let mut q_idx = None;
    for (idx, tok) in rhs.iter().enumerate() {
        match tok {
            TsTok::Punct('(', _) | TsTok::Punct('[', _) | TsTok::Punct('{', _) => depth += 1,
            TsTok::Punct(')', _) | TsTok::Punct(']', _) | TsTok::Punct('}', _) => {
                depth = depth.saturating_sub(1);
            }
            TsTok::Punct('?', _) if depth == 0 => {
                q_idx = Some(idx);
                break;
            }
            _ => {}
        }
    }
    let q = q_idx?;
    let mut colon_idx = None;
    depth = 0;
    for (idx, tok) in rhs[q + 1..].iter().enumerate() {
        match tok {
            TsTok::Punct('(', _) | TsTok::Punct('[', _) | TsTok::Punct('{', _) => depth += 1,
            TsTok::Punct(')', _) | TsTok::Punct(']', _) | TsTok::Punct('}', _) => {
                depth = depth.saturating_sub(1);
            }
            TsTok::Punct(':', _) if depth == 0 => {
                colon_idx = Some(q + 1 + idx);
                break;
            }
            _ => {}
        }
    }
    let c = colon_idx?;
    let lhs_branch = &rhs[q + 1..c];
    let rhs_branch = &rhs[c + 1..];
    if lhs_branch.len() != 1 || rhs_branch.len() != 1 {
        return None;
    }
    let lhs_helper = extract_ts_prefix_rhs(&lhs_branch[0], param_count)?;
    let rhs_helper = extract_ts_prefix_rhs(&rhs_branch[0], param_count)?;
    let mut combined = lhs_helper.base;
    combined.extend(rhs_helper.base);
    Some(TsPrefixHelper {
        base: dedup_strings(combined),
        with_extra_arg: None,
        param_count,
    })
}

fn extract_ts_prefix_rhs(tok: &TsTok, param_count: usize) -> Option<TsPrefixHelper> {
    match tok {
        TsTok::Str(s, _) if s.starts_with('/') || s.contains("/api") => Some(TsPrefixHelper {
            base: vec![strip_query_and_fragment(s).to_string()],
            with_extra_arg: None,
            param_count,
        }),
        TsTok::Template(tpl, _) if tpl.starts_with('/') || tpl.contains("/api") => {
            let expanded = expand_ts_template_multi(tpl, &BTreeMap::new());
            let mut clean: Vec<String> = expanded
                .into_iter()
                .map(|s| strip_query_and_fragment(&s).to_string())
                .filter(|s| s.starts_with('/') || s.contains("/api"))
                .collect();
            clean = dedup_strings(clean);
            if clean.is_empty() {
                return None;
            }
            if param_count >= 2 && clean.len() == 2 {
                clean.sort_by_key(|s| s.len());
                return Some(TsPrefixHelper {
                    base: vec![clean[0].clone()],
                    with_extra_arg: Some(vec![clean[1].clone()]),
                    param_count,
                });
            }
            Some(TsPrefixHelper {
                base: clean,
                with_extra_arg: None,
                param_count,
            })
        }
        _ => None,
    }
}

fn collect_ts_fetch_wrappers(
    tokens: &[TsTok],
    helpers: &BTreeMap<String, TsPrefixHelper>,
) -> BTreeMap<String, TsFetchWrapper> {
    let mut wrappers = BTreeMap::new();
    let mut i = 0usize;
    while i + 2 < tokens.len() {
        if let (TsTok::Ident(kw, _), TsTok::Ident(fn_name, _)) = (&tokens[i], &tokens[i + 1])
            && kw == "function"
            && let Some(open_paren) = find_wrapper_params_start(tokens, i + 2)
            && let Some((first_param, body_start)) = read_wrapper_first_param(tokens, open_paren)
            && let Some(body_end) = find_matching_brace(tokens, body_start)
        {
            let body = &tokens[body_start..body_end];
            let mut j = 0usize;
            while j < body.len() {
                if let TsTok::Ident(call_name, _) = &body[j]
                    && call_name == "fetch"
                    && let Some((args, _)) = read_call_args(body, j + 1)
                    && let Some(url_toks) = args.first()
                    && let [TsTok::Template(tpl, _)] = url_toks.as_slice()
                    && let Some(prefix) = wrapper_template_prefix(tpl, &first_param, helpers)
                {
                    wrappers.insert(
                        fn_name.clone(),
                        TsFetchWrapper {
                            prefix,
                            body_start,
                            body_end,
                        },
                    );
                    break;
                }
                j += 1;
            }
        }
        i += 1;
    }
    wrappers
}

fn find_wrapper_params_start(tokens: &[TsTok], mut idx: usize) -> Option<usize> {
    if idx < tokens.len() && matches!(tokens[idx], TsTok::Punct('<', _)) {
        idx = skip_ts_generics(tokens, idx)?;
    }
    while idx < tokens.len() {
        match tokens[idx] {
            TsTok::Punct('(', _) => return Some(idx),
            TsTok::Punct('{', _) => return None,
            _ => idx += 1,
        }
    }
    None
}

fn read_wrapper_first_param(tokens: &[TsTok], open_paren: usize) -> Option<(String, usize)> {
    let mut param = None;
    let mut depth = 1usize;
    let mut i = open_paren + 1;
    while i < tokens.len() && depth > 0 {
        match &tokens[i] {
            TsTok::Punct('(', _) => depth += 1,
            TsTok::Punct(')', _) => {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    break;
                }
            }
            TsTok::Ident(name, _) if param.is_none() && depth == 1 => {
                param = Some(name.clone());
            }
            _ => {}
        }
        i += 1;
    }
    while i < tokens.len() {
        if matches!(tokens[i], TsTok::Punct('{', _)) {
            return param.map(|p| (p, i));
        }
        i += 1;
    }
    None
}

fn find_matching_brace(tokens: &[TsTok], open_brace: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_brace;
    while i < tokens.len() {
        match tokens[i] {
            TsTok::Punct('{', _) => depth += 1,
            TsTok::Punct('}', _) => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn wrapper_template_prefix(
    tpl: &str,
    param_name: &str,
    helpers: &BTreeMap<String, TsPrefixHelper>,
) -> Option<String> {
    let suffix = format!("${{{param_name}}}");
    let before = tpl.strip_suffix(&suffix)?;
    if before.contains('?') {
        return None;
    }
    let expanded = expand_ts_template_multi(before, helpers);
    let prefix = expanded.into_iter().next()?;
    if prefix == "ORIGIN" {
        return Some(String::new());
    }
    normalize_api_path(&prefix)
}

fn eval_ts_path_expr(
    toks: &[TsTok],
    helpers: &BTreeMap<String, TsPrefixHelper>,
    allow_bare_slash: bool,
) -> Vec<String> {
    if toks.len() == 1 {
        return match &toks[0] {
            TsTok::Str(s, _) => {
                if allow_bare_slash || s.contains("/api") {
                    vec![s.clone()]
                } else {
                    Vec::new()
                }
            }
            TsTok::Template(tpl, _) => {
                let expanded = expand_ts_template_multi(tpl, helpers);
                expanded
                    .into_iter()
                    .filter(|s| allow_bare_slash || s.contains("/api"))
                    .collect()
            }
            TsTok::Ident(ident, _) => helpers
                .get(ident)
                .map(|h| {
                    h.base
                        .iter()
                        .filter(|s| allow_bare_slash || s.contains("/api"))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
    }
    if let (Some(TsTok::Ident(fn_name, _)), Some((args, next_idx))) =
        (toks.first(), read_call_args(toks, 1))
        && next_idx == toks.len()
        && let Some(helper) = helpers.get(fn_name)
    {
        let choices = if helper.param_count >= 2
            && args.len() >= 2
            && let Some(extra) = &helper.with_extra_arg
        {
            extra
        } else {
            &helper.base
        };
        return choices
            .iter()
            .filter(|s| allow_bare_slash || s.contains("/api"))
            .cloned()
            .collect();
    }
    Vec::new()
}

fn split_ts_helper_call(trimmed: &str) -> Option<(&str, usize)> {
    let open = trimmed.find('(')?;
    let close = trimmed.rfind(')')?;
    if close <= open {
        return None;
    }
    let name = trimmed[..open].trim();
    let args_str = trimmed[open + 1..close].trim();
    let arg_count = if args_str.is_empty() {
        0
    } else {
        args_str.split(',').count()
    };
    Some((name, arg_count))
}

fn expand_ts_ternary_branches(
    inner: &str,
    helpers: &BTreeMap<String, TsPrefixHelper>,
) -> Option<Vec<String>> {
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let bytes = inner.as_bytes();
    let mut q_idx = None;
    for (idx, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double && !in_backtick => in_single = !in_single,
            b'"' if !in_single && !in_backtick => in_double = !in_double,
            b'`' if !in_single && !in_double => in_backtick = !in_backtick,
            b'(' | b'[' | b'{' if !in_single && !in_double && !in_backtick => depth += 1,
            b')' | b']' | b'}' if !in_single && !in_double && !in_backtick => {
                depth = depth.saturating_sub(1);
            }
            b'?' if depth == 0 && !in_single && !in_double && !in_backtick => {
                if bytes.get(idx + 1) != Some(&b'.') && bytes.get(idx + 1) != Some(&b'?') {
                    q_idx = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let q = q_idx?;
    let rest = &inner[q + 1..];
    let mut colon_idx = None;
    depth = 0;
    in_single = false;
    in_double = false;
    in_backtick = false;
    for (idx, &b) in rest.as_bytes().iter().enumerate() {
        match b {
            b'\'' if !in_double && !in_backtick => in_single = !in_single,
            b'"' if !in_single && !in_backtick => in_double = !in_double,
            b'`' if !in_single && !in_double => in_backtick = !in_backtick,
            b'(' | b'[' | b'{' if !in_single && !in_double && !in_backtick => depth += 1,
            b')' | b']' | b'}' if !in_single && !in_double && !in_backtick => {
                depth = depth.saturating_sub(1);
            }
            b':' if depth == 0 && !in_single && !in_double && !in_backtick => {
                colon_idx = Some(idx);
                break;
            }
            _ => {}
        }
    }
    let c = colon_idx?;
    let lhs = rest[..c].trim();
    let rhs = rest[c + 1..].trim();
    let mut branches = Vec::new();
    for branch in [lhs, rhs] {
        if let Some(vals) = parse_ts_branch_literal(branch, helpers) {
            branches.extend(vals);
        } else {
            return None;
        }
    }
    Some(dedup_strings(branches))
}

fn parse_ts_branch_literal(
    raw: &str,
    helpers: &BTreeMap<String, TsPrefixHelper>,
) -> Option<Vec<String>> {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return Some(vec![trimmed[1..trimmed.len() - 1].to_string()]);
    }
    if trimmed.len() >= 2 && trimmed.starts_with('`') && trimmed.ends_with('`') {
        let inner = &trimmed[1..trimmed.len() - 1];
        return Some(expand_ts_template_multi(inner, helpers));
    }
    None
}

fn expand_ts_template_multi(tpl: &str, helpers: &BTreeMap<String, TsPrefixHelper>) -> Vec<String> {
    let mut results = vec![String::new()];
    let chars: Vec<char> = tpl.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
            i += 2;
            let start = i;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '{' {
                    depth += 1;
                } else if chars[i] == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            let inner: String = chars[start..i].iter().collect();
            if i < chars.len() {
                i += 1;
            }
            let trimmed = inner.trim();
            if let Some((call_ident, arg_count)) = split_ts_helper_call(trimmed)
                && let Some(helper) = helpers.get(call_ident)
            {
                let choices = if helper.param_count >= 2
                    && arg_count >= 2
                    && let Some(extra) = &helper.with_extra_arg
                {
                    extra
                } else {
                    &helper.base
                };
                results = cartesian_append(results, choices);
            } else if let Some(helper) = helpers.get(trimmed) {
                results = cartesian_append(results, &helper.base);
            } else if trimmed == "origin" || trimmed == "serverOrigin" || trimmed == "originBase" {
                append_to_all(&mut results, "ORIGIN");
            } else if trimmed.starts_with("qs")
                || trimmed.starts_with("locatorQs")
                || trimmed.starts_with("query")
            {
                break;
            } else if let Some(branches) = expand_ts_ternary_branches(trimmed, helpers) {
                if branches.iter().any(|b| b.starts_with('?')) {
                    break;
                }
                results = cartesian_append(results, &branches);
            } else {
                append_to_all(&mut results, "{param}");
            }
        } else {
            let mut ch_buf = [0u8; 4];
            let s = chars[i].encode_utf8(&mut ch_buf);
            append_to_all(&mut results, s);
            i += 1;
        }
    }
    dedup_strings(results)
}

fn extract_fetch_methods(init_toks: &[TsTok]) -> Vec<String> {
    let mut i = 0usize;
    while i + 2 < init_toks.len() {
        if let (TsTok::Ident(key, _), TsTok::Punct(':', _)) = (&init_toks[i], &init_toks[i + 1])
            && key == "method"
        {
            let mut slice = Vec::new();
            let mut j = i + 2;
            let mut depth = 0usize;
            while j < init_toks.len() {
                match init_toks[j] {
                    TsTok::Punct('(', _) | TsTok::Punct('[', _) | TsTok::Punct('{', _) => {
                        depth += 1
                    }
                    TsTok::Punct(')', _) | TsTok::Punct(']', _) | TsTok::Punct('}', _) => {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                    TsTok::Punct(',', _) if depth == 0 => break,
                    _ => {}
                }
                slice.push(init_toks[j].clone());
                j += 1;
            }
            let found = extract_method_literals(&slice);
            if !found.is_empty() {
                return found;
            }
        }
        i += 1;
    }
    Vec::new()
}

fn extract_method_literals(toks: &[TsTok]) -> Vec<String> {
    let mut out = Vec::new();
    for tok in toks {
        if let TsTok::Str(val, _) = tok {
            let upper = val.trim().to_ascii_uppercase();
            if matches!(upper.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH") {
                out.push(upper);
            }
        }
    }
    dedup_strings(out)
}

fn skip_ts_generics(tokens: &[TsTok], lt_idx: usize) -> Option<usize> {
    if lt_idx >= tokens.len() || !matches!(tokens[lt_idx], TsTok::Punct('<', _)) {
        return None;
    }
    let mut depth = 1usize;
    let mut brace_depth = 0usize;
    let mut i = lt_idx + 1;
    while i < tokens.len() && depth > 0 {
        match tokens[i] {
            TsTok::Punct('{', _) => brace_depth += 1,
            TsTok::Punct('}', _) => brace_depth = brace_depth.saturating_sub(1),
            TsTok::Punct('<', _) => depth += 1,
            TsTok::Punct('>', _) => {
                let is_arrow = i > lt_idx + 1 && matches!(tokens[i - 1], TsTok::Punct('=', _));
                if !is_arrow {
                    depth -= 1;
                }
            }
            TsTok::Punct(';', _) if brace_depth == 0 => return None,
            _ => {}
        }
        i += 1;
    }
    if depth == 0 { Some(i) } else { None }
}

fn read_call_args(tokens: &[TsTok], mut open_idx: usize) -> Option<(Vec<Vec<TsTok>>, usize)> {
    if open_idx < tokens.len() && matches!(tokens[open_idx], TsTok::Punct('<', _)) {
        open_idx = skip_ts_generics(tokens, open_idx)?;
    }
    if open_idx >= tokens.len() || !matches!(tokens[open_idx], TsTok::Punct('(', _)) {
        return None;
    }
    let mut args = Vec::new();
    let mut current = Vec::new();
    let mut paren = 1usize;
    let mut brace = 0usize;
    let mut bracket = 0usize;
    let mut i = open_idx + 1;
    while i < tokens.len() && paren > 0 {
        match &tokens[i] {
            TsTok::Punct('(', _) => {
                paren += 1;
                current.push(tokens[i].clone());
            }
            TsTok::Punct(')', _) => {
                paren -= 1;
                if paren == 0 {
                    if !current.is_empty() {
                        args.push(current);
                    }
                    return Some((args, i + 1));
                }
                current.push(tokens[i].clone());
            }
            TsTok::Punct('{', _) => {
                brace += 1;
                current.push(tokens[i].clone());
            }
            TsTok::Punct('}', _) => {
                brace = brace.saturating_sub(1);
                current.push(tokens[i].clone());
            }
            TsTok::Punct('[', _) => {
                bracket += 1;
                current.push(tokens[i].clone());
            }
            TsTok::Punct(']', _) => {
                bracket = bracket.saturating_sub(1);
                current.push(tokens[i].clone());
            }
            TsTok::Punct(',', _) if paren == 1 && brace == 0 && bracket == 0 => {
                args.push(current);
                current = Vec::new();
            }
            other => current.push(other.clone()),
        }
        i += 1;
    }
    None
}

fn tokenize_ts(src: &str) -> Vec<TsTok> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'"' || b == b'\'' {
            let start_line = line;
            let val = read_quoted_string(src, &mut i, &mut line, b as char);
            out.push(TsTok::Str(val, start_line));
            continue;
        }
        if b == b'`' {
            let start_line = line;
            let val = read_template_literal(src, &mut i, &mut line);
            out.push(TsTok::Template(val, start_line));
            continue;
        }
        if (b as char).is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && ((bytes[i] as char).is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] == b'$')
            {
                i += 1;
            }
            out.push(TsTok::Ident(src[start..i].to_string(), line));
            continue;
        }
        if matches!(
            b,
            b'(' | b')'
                | b'{'
                | b'}'
                | b'['
                | b']'
                | b','
                | b'.'
                | b':'
                | b'='
                | b'>'
                | b'<'
                | b'?'
                | b';'
        ) {
            out.push(TsTok::Punct(b as char, line));
            i += 1;
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
    }
    out
}

fn read_quoted_string(src: &str, idx: &mut usize, line: &mut usize, quote: char) -> String {
    let mut out = String::new();
    let mut chars = src[*idx..].char_indices();
    chars.next();
    let mut end_offset = src.len() - *idx;
    while let Some((off, ch)) = chars.next() {
        if ch == '\\' {
            if let Some((_, esc)) = chars.next() {
                if esc == '\n' {
                    *line += 1;
                } else {
                    out.push(esc);
                }
            }
            continue;
        }
        if ch == quote {
            end_offset = off + ch.len_utf8();
            break;
        }
        if ch == '\n' {
            *line += 1;
        }
        out.push(ch);
    }
    *idx += end_offset;
    out
}

fn read_template_literal(src: &str, idx: &mut usize, line: &mut usize) -> String {
    let bytes = src.as_bytes();
    let mut out = String::new();
    let mut i = *idx + 1;
    let mut depth = 0usize;
    while i < bytes.len() {
        let ch = src[i..].chars().next().unwrap_or('\0');
        let clen = ch.len_utf8();
        if ch == '\\' && depth == 0 {
            out.push(ch);
            i += clen;
            if i < bytes.len() {
                let next_ch = src[i..].chars().next().unwrap_or('\0');
                if next_ch == '\n' {
                    *line += 1;
                }
                out.push(next_ch);
                i += next_ch.len_utf8();
            }
            continue;
        }
        if ch == '$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            depth += 1;
            out.push_str("${");
            i += 2;
            continue;
        }
        if ch == '{' && depth > 0 {
            depth += 1;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '}' && depth > 0 {
            depth -= 1;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '`' && depth == 0 {
            i += 1;
            break;
        }
        if ch == '\n' {
            *line += 1;
        }
        out.push(ch);
        i += clen;
    }
    *idx = i;
    out
}

pub fn extract_gpui_guards_from_src(
    src: &str,
    source_file: &str,
    out: &mut BTreeSet<String>,
) -> Result<(), String> {
    let file = syn::parse_file(src)
        .map_err(|err| format!("failed to parse rust file {source_file}: {err}"))?;
    let mut visitor = GpuiGuardFileVisitor { guards: out };
    visitor.visit_file(&file);
    Ok(())
}

struct GpuiGuardFileVisitor<'a> {
    guards: &'a mut BTreeSet<String>,
}

impl<'ast> Visit<'ast> for GpuiGuardFileVisitor<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(item_mod) => {
                if has_test_or_cfg_test_attr(&item_mod.attrs) {
                    return;
                }
                visit::visit_item_mod(self, item_mod);
            }
            Item::Fn(item_fn) => {
                if has_test_or_cfg_test_attr(&item_fn.attrs) {
                    return;
                }
                let mut fn_v = GpuiGuardFnVisitor::default();
                fn_v.visit_block(&item_fn.block);
                if fn_v.has_capability_api {
                    self.guards.extend(fn_v.ids);
                }
            }
            Item::Impl(item_impl) => {
                if has_test_or_cfg_test_attr(&item_impl.attrs) {
                    return;
                }
                for impl_item in &item_impl.items {
                    if let syn::ImplItem::Fn(method) = impl_item
                        && !has_test_or_cfg_test_attr(&method.attrs)
                    {
                        let mut fn_v = GpuiGuardFnVisitor::default();
                        fn_v.visit_block(&method.block);
                        if fn_v.has_capability_api {
                            self.guards.extend(fn_v.ids);
                        }
                    }
                }
            }
            _ => visit::visit_item(self, item),
        }
    }
}

#[derive(Default)]
struct GpuiGuardFnVisitor {
    has_capability_api: bool,
    ids: Vec<String>,
}

impl<'ast> Visit<'ast> for GpuiGuardFnVisitor {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Field(ef) => {
                if let syn::Member::Named(ident) = &ef.member
                    && ident == "capabilities"
                {
                    self.has_capability_api = true;
                }
            }
            Expr::MethodCall(mc) => {
                let name = mc.method.to_string();
                if name.contains("capability") || name == "capabilities" {
                    self.has_capability_api = true;
                }
            }
            Expr::Path(ep) => {
                let segs: Vec<String> = ep
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect();
                if segs.len() >= 2 && segs[segs.len() - 2] == "CapabilityId" {
                    self.ids
                        .push(format!("CapabilityId::{}", segs[segs.len() - 1]));
                }
                if segs.iter().any(|s| {
                    s == "CapabilityState"
                        || s == "capabilities"
                        || s.starts_with("capability_")
                        || s.ends_with("_capability")
                }) {
                    self.has_capability_api = true;
                }
            }
            _ => {}
        }
        visit::visit_expr(self, expr);
    }
}

pub fn extract_web_guards_from_src(src: &str, out: &mut BTreeSet<String>) {
    let tokens = tokenize_ts(src);
    let mut i = 0usize;
    while i < tokens.len() {
        if let TsTok::Ident(name, _) = &tokens[i] {
            if name == "capabilityState"
                && let Some((args, next_idx)) = read_call_args(&tokens, i + 1)
            {
                if let Some([TsTok::Str(cap_id, _)]) = args.get(1).map(|v| v.as_slice()) {
                    out.insert(cap_id.clone());
                }
                i = next_idx;
                continue;
            }
            if name == "capabilities"
                && let Some((cap_id, next_idx)) = match_capabilities_items_index(&tokens, i)
            {
                out.insert(cap_id);
                i = next_idx;
                continue;
            }
        }
        i += 1;
    }
}

fn match_capabilities_items_index(tokens: &[TsTok], start: usize) -> Option<(String, usize)> {
    let mut i = start + 1;
    if i < tokens.len() && matches!(tokens[i], TsTok::Punct('?', _)) {
        i += 1;
    }
    if i >= tokens.len() || !matches!(tokens[i], TsTok::Punct('.', _)) {
        return None;
    }
    i += 1;
    if i >= tokens.len() || !matches!(&tokens[i], TsTok::Ident(id, _) if id == "items") {
        return None;
    }
    i += 1;
    if i < tokens.len() && matches!(tokens[i], TsTok::Punct('?', _)) {
        i += 1;
    }
    if i < tokens.len() && matches!(tokens[i], TsTok::Punct('.', _)) {
        i += 1;
    }
    if i + 2 < tokens.len()
        && matches!(tokens[i], TsTok::Punct('[', _))
        && let TsTok::Str(cap_id, _) = &tokens[i + 1]
        && matches!(tokens[i + 2], TsTok::Punct(']', _))
    {
        return Some((cap_id.clone(), i + 3));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        extract_gpui_guards_from_src, extract_rust_calls, extract_web_calls,
        extract_web_guards_from_src, is_skipped_rust_path, normalize_api_path,
    };
    use std::collections::BTreeSet;

    #[test]
    fn rust_extractor_tracks_format_vars_and_path_segments_mut() {
        let src = r#"
impl DeskClient {
    pub async fn get_si(&self, project_id: &str) -> Result<(), DeskError> {
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("x".into()))?
            .push(project_id)
            .push("self-improvement")
            .push("refresh");
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }

    pub async fn bot_op(&self, bot_id: &str, routine_id: &str) -> Result<(), DeskError> {
        let tail = format!("routines/{routine_id}/run");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let _ = self.bots_send_json(Method::POST, url, Some(&body)).await;
        Ok(())
    }

    pub async fn room_op(&self, room_id: &str) -> Result<(), DeskError> {
        self.send_room_request(Method::GET, Some(room_id), &["messages"], None, None).await
    }
}
#[cfg(test)]
mod tests {
    fn test_only() {
        let url = self.config.http_url("api/test-only-ignored").unwrap();
        let _ = self.authorized_request(Method::GET, url);
    }
}
"#;
        let calls = extract_rust_calls(src, "test.rs").expect("parse");
        let pairs: Vec<_> = calls
            .iter()
            .map(|c| (c.method.as_str(), c.path.as_str()))
            .collect();
        assert!(
            pairs.contains(&("POST", "/api/projects/{param}/self-improvement/refresh")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/bots/{param}/routines/{param}/run")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("GET", "/api/rooms/{param}/messages")),
            "{pairs:?}"
        );
        assert!(!pairs.iter().any(|(_, p)| p.contains("test-only-ignored")));
    }

    #[test]
    fn web_extractor_tracks_fetcher_ternary_and_direct_fetch() {
        let src = r#"
export function httpAgentConfigApi(http: Fetcher) {
  const { get, post, call } = http;
  const base = (id: string) => `/sessions/${enc(id)}/browser`;
  const qPath = (sid: string, mid?: string) => `/sessions/${enc(sid)}/queue${mid ? `/${enc(mid)}` : ""}`;
  return {
    write: (req, opts) => call(opts?.create ? "POST" : "PUT", "/agent-config/file", req),
    nav: (id) => post(`${base(id)}/navigate`, {}),
    diff: (req) => post("/agent-config/diff", req),
    status: (o) => get(`/setup/status${o?.refresh ? "?refresh=1" : ""}`),
    listQueue: (sid) => get(qPath(sid)),
    sendNow: (sid, mid) => post(`${qPath(sid, mid)}/send-now`, {}),
    toggle: (id, enabled) => post(`/automations/${id}/${enabled ? "enable" : "disable"}`, {}),
  };
}
async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  return fetch(`${serverOrigin}/api/channels${path}`, init) as Promise<T>;
}
export async function directFetch(id: string) {
  await fetch(`${serverOrigin}/api/bots/templates/${id}/preview`, { method: "POST" });
  await fetch("/api/bots/templates");
  await requestJson("/connectors");
  await requestJson(`/connectors/${id}`, { method: "PUT" });
}
"#;
        let calls = extract_web_calls(src, "web.ts");
        let pairs: Vec<_> = calls
            .iter()
            .map(|c| (c.method.as_str(), c.path.as_str()))
            .collect();
        assert!(
            pairs.contains(&("POST", "/api/agent-config/file")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("PUT", "/api/agent-config/file")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/sessions/{param}/browser/navigate")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/agent-config/diff")),
            "{pairs:?}"
        );
        assert!(pairs.contains(&("GET", "/api/setup/status")), "{pairs:?}");
        assert!(
            pairs.contains(&("GET", "/api/sessions/{param}/queue")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/sessions/{param}/queue/{param}/send-now")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/automations/{param}/enable")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/automations/{param}/disable")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/bots/templates/{param}/preview")),
            "{pairs:?}"
        );
        assert!(pairs.contains(&("GET", "/api/bots/templates")), "{pairs:?}");
        assert!(
            pairs.contains(&("GET", "/api/channels/connectors")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("PUT", "/api/channels/connectors/{param}")),
            "{pairs:?}"
        );
        assert!(
            !pairs
                .iter()
                .any(|(_, p)| p.contains("/api/channels{param}"))
        );
        assert_eq!(
            normalize_api_path("api/sessions/${id}/browser?tab=1"),
            Some("/api/sessions/{param}/browser".to_string())
        );
    }

    #[test]
    fn rust_extractor_expands_match_and_matches_action_literals() {
        let src = r#"
impl DeskClient {
    pub async fn ctrl(&self, pid: &str, action: &str) -> Result<(), DeskError> {
        let clean_action = match action {
            "kill-switch" | "factory/resume" => action,
            _ => return Ok(()),
        };
        let url = self.config().http_url(&format!("api/projects/{pid}/{clean_action}"))?;
        let _ = self.bots_send_json(Method::POST, url, None::<&()>).await;
        Ok(())
    }

    pub async fn incident(&self, action: &str) -> Result<(), DeskError> {
        let valid = matches!(action, "report" | "tracking");
        let url = self.config().http_url(&format!("api/af/incidents/{action}"))?;
        let _ = self.bots_send_json(Method::POST, url, None::<&()>).await;
        Ok(())
    }
}
"#;
        let calls = extract_rust_calls(src, "ops.rs").expect("parse");
        let pairs: Vec<_> = calls
            .iter()
            .map(|c| (c.method.as_str(), c.path.as_str()))
            .collect();
        assert!(
            pairs.contains(&("POST", "/api/projects/{param}/kill-switch")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/projects/{param}/factory/resume")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/af/incidents/report")),
            "{pairs:?}"
        );
        assert!(
            pairs.contains(&("POST", "/api/af/incidents/tracking")),
            "{pairs:?}"
        );
    }

    #[test]
    fn extractor_recovers_r1_blocked_web_and_rust_routes_and_skips_tests() {
        let web_src = r#"
const enc = encodeURIComponent;
const rolePath = (role: string, projectId: string | null) =>
  role === "orchestrator"
    ? "/orchestration/orchestrator"
    : `/orchestration/projects/${enc(projectId ?? "")}/pm`;
function artifactApiPath(reqId: string): string {
  return `/qa/requests/${enc(reqId)}/artifacts/log`;
}
async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  return fetch(`${serverOrigin}/api/channels${path}`, init) as Promise<T>;
}
async function fetchJsonOptional<T>(path: string, signal?: AbortSignal): Promise<T | null> {
  return fetch(`${serverOrigin}${path}`, { credentials: "include", signal }) as Promise<T | null>;
}
export async function fetchBotSkillHealthSummary(days = 7) {
  return fetch(`${serverOrigin}/api/bots/health-summary?days=${days}`);
}
export function api(http: Fetcher, origin: string) {
  const { get, post } = http;
  const base = `${origin}/api/auth`;
  const mentionsFrom = async (path: string) => get(path);
  return {
    send: (r, pid) => post(`${rolePath(r, pid)}/messages`, {}),
    artifact: (id) => http.raw("GET", artifactApiPath(id)),
    authStatus: () => fetch(`${base}/status`),
    kill: (pid) => post<unknown>(`/projects/${pid}/kill-switch`, {}),
    mentions: (pid) => mentionsFrom(`/projects/${pid}/files`),
    connectors: () => requestJson<{ items: string[] }>("/connectors"),
    connectorTest: (p) => requestJson<{ ok: boolean; error: string | null }>(`/connectors/${p}/test`, { method: "POST" }),
    packs: () => fetchJsonOptional<{ packs?: string[] }>("/api/bots/packs"),
    stream: (bid) => new EventSource(`${origin}/api/bots/${bid}/computer/stream`),
    gc: () => executeAf("gc", {}),
  };
}
"#;
        let web_calls = extract_web_calls(web_src, "web.ts");
        let web_pairs: Vec<_> = web_calls
            .iter()
            .map(|c| (c.method.as_str(), c.path.as_str()))
            .collect();
        for expected in [
            ("POST", "/api/orchestration/orchestrator/messages"),
            ("POST", "/api/orchestration/projects/{param}/pm/messages"),
            ("GET", "/api/qa/requests/{param}/artifacts/log"),
            ("GET", "/api/auth/status"),
            ("POST", "/api/projects/{param}/kill-switch"),
            ("GET", "/api/projects/{param}/files"),
            ("GET", "/api/channels/connectors"),
            ("POST", "/api/channels/connectors/{param}/test"),
            ("GET", "/api/bots/packs"),
            ("GET", "/api/bots/health-summary"),
            ("GET", "/api/bots/{param}/computer/stream"),
            ("POST", "/api/af/gc"),
        ] {
            assert!(
                web_pairs.contains(&expected),
                "missing {expected:?} in {web_pairs:?}"
            );
        }

        let rust_src = r#"
const SESSIONS: &str = "api/qa/browser/sessions";
impl DeskClient {
    pub async fn list_qa(&self) -> Result<(), DeskError> {
        let _ = self.get_json(SESSIONS).await;
        let _ = self.network_send_json(Method::GET, self.config.http_url("api/network")?, None::<&()>).await;
        let url = self.session_url("s1", "work-items")?;
        let _ = self.get_url_json(url).await;
        let url2 = self.account_url("a1", Some("refresh"))?;
        let _ = self.bots_send_json(Method::POST, url2, None::<&()>).await;
        let url3 = self.browser_url("b1", &["navigate"])?;
        let _ = self.post_url_json(url3, &()).await;
        let _ = self.get_bytes(self.browser_url("b1", &["screenshot"])?.path()).await;
        let _ = self.get_bytes(self.mobile_url(QaPlatform::Ios, "d1", "screenshot")?.path()).await;
        let _ = self.authorized_stream_request(Method::GET, self.config.http_url("api/bots/b1/computer/stream")?);
        let h_url = self.config.http_url("api/health")?;
        let _ = get_unauthenticated_json(&self.http, h_url, "127.0.0.1").await;
        let ex_url = base.join("api/auth/device/exchange")?;
        let _ = self.http.post(ex_url).send().await;
        Ok(())
    }

    #[tokio::test]
    async fn fake_test_route() {
        let _ = self.get_json("api/fake-test-route").await;
    }
}
"#;
        let rust_calls = extract_rust_calls(rust_src, "client.rs").expect("parse");
        let rust_pairs: Vec<_> = rust_calls
            .iter()
            .map(|c| (c.method.as_str(), c.path.as_str()))
            .collect();
        for expected in [
            ("GET", "/api/qa/browser/sessions"),
            ("GET", "/api/network"),
            ("GET", "/api/sessions/{param}/work-items"),
            ("POST", "/api/provider-accounts/{param}/refresh"),
            ("POST", "/api/qa/browser/sessions/{param}/navigate"),
            ("GET", "/api/qa/browser/sessions/{param}/screenshot"),
            ("GET", "/api/qa/mobile/devices/{param}/{param}/screenshot"),
            ("GET", "/api/bots/b1/computer/stream"),
            ("GET", "/api/health"),
            ("POST", "/api/auth/device/exchange"),
        ] {
            assert!(
                rust_pairs.contains(&expected),
                "missing {expected:?} in {rust_pairs:?}"
            );
        }
        assert!(
            !rust_pairs
                .iter()
                .any(|(_, p)| p.contains("fake-test-route"))
        );
        assert!(is_skipped_rust_path(
            "experiments/desk-gpui/crates/desk-gpui/src/chat_transport_tests.rs"
        ));
    }

    #[test]
    fn capability_guard_extractors_require_canonical_api_and_ignore_comments_and_tests() {
        let gpui_src = r#"
fn render_ok(snap: &Snapshot) {
    if is_cap(&snap.capabilities, CapabilityId::BotsTemplates) {}
}
fn render_wrong_enum(snap: &Snapshot) {
    let _ = (&snap.capabilities, Capability::BotsWorkflowDefinitions);
}
fn render_comment_only() {
    // snap.capabilities CapabilityId::VoiceSpeech
}
#[cfg(test)]
mod tests {
    fn in_test(snap: &Snapshot) {
        let _ = (&snap.capabilities, CapabilityId::GithubSync);
    }
}
"#;
        let mut gpui_guards = BTreeSet::new();
        extract_gpui_guards_from_src(gpui_src, "pane.rs", &mut gpui_guards).expect("parse");
        assert!(gpui_guards.contains("CapabilityId::BotsTemplates"));
        assert!(!gpui_guards.contains("Capability::BotsWorkflowDefinitions"));
        assert!(!gpui_guards.contains("CapabilityId::VoiceSpeech"));
        assert!(!gpui_guards.contains("CapabilityId::GithubSync"));

        let web_src = r#"
// capabilityState(snapshot.capabilities, "voice.speech")
const ok1 = capabilityState(snapshot.capabilities, "bots.templates");
const ok2 = snapshot.capabilities?.items?.["github.sync"];
const ignoredString = "bots.workflow_definitions";
"#;
        let mut web_guards = BTreeSet::new();
        extract_web_guards_from_src(web_src, &mut web_guards);
        assert!(web_guards.contains("bots.templates"));
        assert!(web_guards.contains("github.sync"));
        assert!(!web_guards.contains("voice.speech"));
        assert!(!web_guards.contains("bots.workflow_definitions"));
    }
}
