use std::collections::{BTreeMap, BTreeSet};

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Expr, ExprCall, ExprForLoop, ExprLit, ExprMacro, ExprMethodCall, Item, Lit, Local, Pat, Stmt,
};

use crate::wiring_inventory::{ClientHttpCall, normalize_api_path};

pub(crate) fn has_test_or_cfg_test_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if attr.path().is_ident("cfg") {
            return match attr.parse_args::<syn::Meta>() {
                Ok(meta) => cfg_meta_requires_test(&meta).unwrap_or(false),
                Err(_) => false,
            };
        }
        attr.path()
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "test")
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

fn item_attrs(item: &Item) -> &[syn::Attribute] {
    match item {
        Item::Const(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::ExternCrate(i) => &i.attrs,
        Item::Fn(i) => &i.attrs,
        Item::ForeignMod(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Macro(i) => &i.attrs,
        Item::Mod(i) => &i.attrs,
        Item::Static(i) => &i.attrs,
        Item::Struct(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        Item::TraitAlias(i) => &i.attrs,
        Item::Type(i) => &i.attrs,
        Item::Union(i) => &i.attrs,
        Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

fn expr_attrs(expr: &Expr) -> &[syn::Attribute] {
    match expr {
        Expr::Array(e) => &e.attrs,
        Expr::Assign(e) => &e.attrs,
        Expr::Async(e) => &e.attrs,
        Expr::Await(e) => &e.attrs,
        Expr::Binary(e) => &e.attrs,
        Expr::Block(e) => &e.attrs,
        Expr::Break(e) => &e.attrs,
        Expr::Call(e) => &e.attrs,
        Expr::Cast(e) => &e.attrs,
        Expr::Closure(e) => &e.attrs,
        Expr::Const(e) => &e.attrs,
        Expr::Continue(e) => &e.attrs,
        Expr::Field(e) => &e.attrs,
        Expr::ForLoop(e) => &e.attrs,
        Expr::Group(e) => &e.attrs,
        Expr::If(e) => &e.attrs,
        Expr::Index(e) => &e.attrs,
        Expr::Let(e) => &e.attrs,
        Expr::Lit(e) => &e.attrs,
        Expr::Loop(e) => &e.attrs,
        Expr::Macro(e) => &e.attrs,
        Expr::Match(e) => &e.attrs,
        Expr::MethodCall(e) => &e.attrs,
        Expr::Paren(e) => &e.attrs,
        Expr::Path(e) => &e.attrs,
        Expr::Range(e) => &e.attrs,
        Expr::Reference(e) => &e.attrs,
        Expr::Repeat(e) => &e.attrs,
        Expr::Return(e) => &e.attrs,
        Expr::Struct(e) => &e.attrs,
        Expr::Try(e) => &e.attrs,
        Expr::TryBlock(e) => &e.attrs,
        Expr::Tuple(e) => &e.attrs,
        Expr::Unary(e) => &e.attrs,
        Expr::Unsafe(e) => &e.attrs,
        Expr::While(e) => &e.attrs,
        Expr::Yield(e) => &e.attrs,
        _ => &[],
    }
}

pub fn extract_rust_calls(src: &str, source_file: &str) -> Result<Vec<ClientHttpCall>, String> {
    let file = syn::parse_file(src)
        .map_err(|err| format!("failed to parse rust file {source_file}: {err}"))?;
    let consts = collect_rust_consts(&file.items);
    Ok(extract_rust_calls_from_ast(&file, &consts, source_file))
}

pub(crate) fn extract_rust_calls_from_ast(
    file: &syn::File,
    consts: &BTreeMap<String, Vec<String>>,
    source_file: &str,
) -> Vec<ClientHttpCall> {
    let literal_args = LiteralArgs::collect(file);
    let mut visitor = RustFileVisitor {
        source_file: source_file.to_string(),
        consts,
        literal_args: &literal_args,
        calls: Vec::new(),
    };
    visitor.visit_file(file);
    visitor.calls
}

pub(crate) fn extract_rust_block_calls(
    source_file: &str,
    consts: &BTreeMap<String, Vec<String>>,
    block: &syn::Block,
) -> Vec<(ClientHttpCall, usize)> {
    let mut fn_visitor = RustFnVisitor::new(source_file, consts);
    fn_visitor.visit_block(block);
    fn_visitor
        .calls
        .into_iter()
        .zip(fn_visitor.call_cols)
        .collect()
}

pub(crate) fn collect_rust_consts(items: &[Item]) -> BTreeMap<String, Vec<String>> {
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

type ArgValues = Vec<Option<BTreeSet<String>>>;

#[derive(Default)]
pub(crate) struct LiteralArgs {
    calls: BTreeMap<String, ArgValues>,
    pub(crate) definitions: BTreeMap<String, usize>,
    unresolved: BTreeSet<String>,
    has_submodule_file: bool,
}

impl LiteralArgs {
    pub(crate) fn collect(file: &syn::File) -> Self {
        let mut out = Self::default();
        out.visit_file(file);
        out
    }

    pub(crate) fn method_env(
        &self,
        consts: &BTreeMap<String, Vec<String>>,
        item_impl: &syn::ItemImpl,
        method: &syn::ImplItemFn,
    ) -> BTreeMap<String, Vec<String>> {
        let mut env = consts.clone();
        let name = method.sig.ident.to_string();
        let params: Vec<Option<String>> = method
            .sig
            .inputs
            .iter()
            .filter_map(|input| match input {
                syn::FnArg::Typed(arg) => Some(extract_pat_ident(&arg.pat)),
                syn::FnArg::Receiver(_) => None,
            })
            .collect();
        for param in params.iter().flatten() {
            env.remove(param);
        }
        let only_called_here = matches!(method.vis, syn::Visibility::Inherited)
            && item_impl.trait_.is_none()
            && !self.has_submodule_file
            && !self.unresolved.contains(&name)
            && self.definitions.get(&name) == Some(&1);
        if let Some(args) = self.calls.get(&name).filter(|_| only_called_here) {
            let fixed = FixedBindings::collect(&method.sig, &method.block);
            for (param, values) in params.into_iter().zip(args) {
                if let (Some(param), Some(values)) = (param, values)
                    && fixed.contains(&param)
                {
                    env.insert(param, values.iter().cloned().collect());
                }
            }
        }
        env
    }

    fn mark_tokens_unresolved(&mut self, tokens: proc_macro2::TokenStream) {
        collect_token_idents(tokens, &mut self.unresolved);
    }
}

pub(super) fn collect_token_idents(tokens: proc_macro2::TokenStream, out: &mut BTreeSet<String>) {
    for token in tokens {
        match token {
            proc_macro2::TokenTree::Ident(ident) => {
                out.insert(ident.to_string());
            }
            proc_macro2::TokenTree::Group(group) => {
                collect_token_idents(group.stream(), out);
            }
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for LiteralArgs {
    fn visit_item(&mut self, item: &'ast Item) {
        if has_test_or_cfg_test_attr(item_attrs(item)) {
            return;
        }
        if matches!(item, Item::Mod(module) if module.content.is_none()) {
            self.has_submodule_file = true;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        if has_test_or_cfg_test_attr(&method.attrs) {
            return;
        }
        visit::visit_impl_item_fn(self, method);
    }

    fn visit_signature(&mut self, sig: &'ast syn::Signature) {
        *self.definitions.entry(sig.ident.to_string()).or_insert(0) += 1;
        visit::visit_signature(self, sig);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if path.path.segments.len() > 1
            && let Some(last) = path.path.segments.last()
        {
            self.unresolved.insert(last.ident.to_string());
        }
        visit::visit_expr_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.mark_tokens_unresolved(mac.tokens.clone());
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let values: ArgValues = call
            .args
            .iter()
            .map(|arg| match arg {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(lit), ..
                }) => Some(BTreeSet::from([lit.value()])),
                _ => None,
            })
            .collect();
        match self.calls.entry(call.method.to_string()) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(values);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let known = slot.get_mut();
                known.truncate(values.len());
                for (seen, next) in known.iter_mut().zip(values) {
                    *seen = match (seen.take(), next) {
                        (Some(mut seen), Some(next)) => {
                            seen.extend(next);
                            Some(seen)
                        }
                        _ => None,
                    };
                }
            }
        }
        visit::visit_expr_method_call(self, call);
    }
}

#[derive(Default)]
pub(crate) struct FixedBindings {
    names: BTreeMap<String, bool>,
}

impl FixedBindings {
    pub(crate) fn collect(sig: &syn::Signature, block: &syn::Block) -> Self {
        let mut out = Self::default();
        out.visit_signature(sig);
        out.visit_block(block);
        out
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.get(name) == Some(&true)
    }
}

impl<'ast> Visit<'ast> for FixedBindings {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.names
            .entry(pat.ident.to_string())
            .and_modify(|fixed| *fixed = false)
            .or_insert(pat.mutability.is_none());
        visit::visit_pat_ident(self, pat);
    }
}

struct RustFileVisitor<'a> {
    source_file: String,
    consts: &'a BTreeMap<String, Vec<String>>,
    literal_args: &'a LiteralArgs,
    calls: Vec<ClientHttpCall>,
}

impl<'ast> Visit<'ast> for RustFileVisitor<'_> {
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
                let mut fn_visitor = RustFnVisitor::new(&self.source_file, self.consts);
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
                        let env = self.literal_args.method_env(self.consts, item_impl, method);
                        let mut fn_visitor = RustFnVisitor::new(&self.source_file, &env);
                        fn_visitor.visit_block(&method.block);
                        self.calls.extend(fn_visitor.calls);
                    }
                }
            }
            _ => visit::visit_item(self, item),
        }
    }
}

#[derive(Default)]
struct ScopeFrame {
    env: BTreeMap<String, Option<Vec<String>>>,
    methods_env: BTreeMap<String, Option<Vec<String>>>,
    segs_aliases: BTreeMap<String, Option<String>>,
}

struct RustFnVisitor {
    source_file: String,
    env: BTreeMap<String, Vec<String>>,
    methods_env: BTreeMap<String, Vec<String>>,
    segs_aliases: BTreeMap<String, String>,
    scope_stack: Vec<ScopeFrame>,
    calls: Vec<ClientHttpCall>,
    call_cols: Vec<usize>,
    cur_col: usize,
}

impl RustFnVisitor {
    fn new(source_file: &str, consts: &BTreeMap<String, Vec<String>>) -> Self {
        Self {
            source_file: source_file.to_string(),
            env: consts.clone(),
            methods_env: BTreeMap::new(),
            segs_aliases: BTreeMap::new(),
            scope_stack: Vec::new(),
            calls: Vec::new(),
            call_cols: Vec::new(),
            cur_col: 0,
        }
    }

    fn set_env_var(&mut self, ident: String, val: Option<Vec<String>>) {
        if let Some(frame) = self.scope_stack.last_mut() {
            frame
                .env
                .entry(ident.clone())
                .or_insert_with(|| self.env.get(&ident).cloned());
        }
        match val {
            Some(v) => {
                self.env.insert(ident, v);
            }
            None => {
                self.env.remove(&ident);
            }
        }
    }

    fn set_methods_var(&mut self, ident: String, val: Option<Vec<String>>) {
        if let Some(frame) = self.scope_stack.last_mut() {
            frame
                .methods_env
                .entry(ident.clone())
                .or_insert_with(|| self.methods_env.get(&ident).cloned());
        }
        match val {
            Some(v) => {
                self.methods_env.insert(ident, v);
            }
            None => {
                self.methods_env.remove(&ident);
            }
        }
    }

    fn set_segs_alias(&mut self, ident: String, url_var: String) {
        if let Some(frame) = self.scope_stack.last_mut() {
            frame
                .segs_aliases
                .entry(ident.clone())
                .or_insert_with(|| self.segs_aliases.get(&ident).cloned());
        }
        self.segs_aliases.insert(ident, url_var);
    }

    fn pop_scope(&mut self) {
        let Some(frame) = self.scope_stack.pop() else {
            return;
        };
        for (k, prev) in frame.env {
            match prev {
                Some(v) => {
                    self.env.insert(k, v);
                }
                None => {
                    self.env.remove(&k);
                }
            }
        }
        for (k, prev) in frame.methods_env {
            match prev {
                Some(v) => {
                    self.methods_env.insert(k, v);
                }
                None => {
                    self.methods_env.remove(&k);
                }
            }
        }
        for (k, prev) in frame.segs_aliases {
            match prev {
                Some(v) => {
                    self.segs_aliases.insert(k, v);
                }
                None => {
                    self.segs_aliases.remove(&k);
                }
            }
        }
    }

    fn record_call(&mut self, line: usize, methods: Vec<String>, paths: Vec<String>) {
        for method in &methods {
            for path in &paths {
                if let Some(norm) = normalize_rust_local_api_path(path) {
                    self.calls.push(ClientHttpCall {
                        client: "gpui".to_string(),
                        method: method.clone(),
                        path: norm,
                        source_file: self.source_file.clone(),
                        line,
                    });
                    self.call_cols.push(self.cur_col);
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

    fn resolve_path_or_param(&self, expr: &Expr) -> Vec<String> {
        let paths = self.resolve_paths(expr);
        if paths.is_empty() {
            vec!["{param}".to_string()]
        } else {
            paths
        }
    }

    fn resolve_bot_scoped_tail_paths(&self, tail_expr: &Expr) -> Vec<String> {
        let inner = self.resolve_paths(tail_expr);
        if inner.is_empty() {
            vec!["api/bots/{param}/{param}".to_string()]
        } else {
            inner
                .into_iter()
                .map(|tail| format!("api/bots/{{param}}/{}", tail.trim_start_matches('/')))
                .collect()
        }
    }

    fn resolve_method_call_paths(&self, mc: &ExprMethodCall) -> Vec<String> {
        let name = mc.method.to_string();
        match name.as_str() {
            "http_url" | "genui_url" | "url_with_optional_project" => {
                if let Some(arg) = mc.args.first() {
                    return self.resolve_paths(arg);
                }
                Vec::new()
            }
            "join" => {
                let Some(arg) = mc.args.first() else {
                    return Vec::new();
                };
                let joined_args = self.resolve_paths(arg);
                if joined_args.is_empty() {
                    return Vec::new();
                }
                let raw_bases = self.resolve_paths(&mc.receiver);
                if raw_bases.is_empty() {
                    return Vec::new();
                }
                let mut out = Vec::with_capacity(raw_bases.len() * joined_args.len());
                for base in &raw_bases {
                    for rel in &joined_args {
                        out.push(join_url_strings(base, rel));
                    }
                }
                dedup_strings(out)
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
            "build_room_url" => {
                let mut bases = mc
                    .args
                    .first()
                    .map(|a| self.resolve_paths(a))
                    .unwrap_or_default();
                if bases.is_empty() {
                    bases.push("api/rooms".to_string());
                }
                if let Some(room_arg) = mc.args.iter().nth(1)
                    && !matches!(room_arg, Expr::Path(p) if p.path.is_ident("None"))
                {
                    append_to_all(&mut bases, "/{param}");
                }
                if let Some(tail_arg) = mc.args.iter().nth(2)
                    && let Some(tail) = str_slice_array(tail_arg)
                {
                    for seg in &tail.elems {
                        append_to_all(&mut bases, "/");
                        bases = cartesian_append(bases, &self.resolve_path_or_param(seg));
                    }
                }
                bases
            }
            "bot_scoped_url" => {
                let suffix = mc.args.iter().nth(1);
                match suffix {
                    Some(Expr::Path(p)) if p.path.is_ident("None") => {
                        vec!["api/bots/{param}".to_string()]
                    }
                    Some(Expr::Call(ec)) if is_some_call(ec) => ec
                        .args
                        .first()
                        .map(|a| self.resolve_bot_scoped_tail_paths(a))
                        .unwrap_or_else(|| vec!["api/bots/{param}/{param}".to_string()]),
                    _ => vec!["api/bots/{param}".to_string()],
                }
            }
            "unwrap_or_else" => {
                let Expr::MethodCall(map) = mc.receiver.as_ref() else {
                    return Vec::new();
                };
                if map.method != "map" {
                    return Vec::new();
                }
                let (Some(Expr::Closure(mapped)), Some(Expr::Closure(fallback))) =
                    (map.args.first(), mc.args.first())
                else {
                    return Vec::new();
                };
                let mut nested = Self::new(&self.source_file, &self.env);
                for ident in mapped.inputs.iter().filter_map(extract_pat_ident) {
                    nested.env.remove(&ident);
                }
                let mut paths = nested.resolve_path_or_param(&mapped.body);
                paths.extend(self.resolve_path_or_param(&fallback.body));
                dedup_strings(paths)
            }
            "as_str" | "clone" | "trim" | "to_string" | "to_owned" | "path" => {
                self.resolve_paths(&mc.receiver)
            }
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
        if let Expr::Path(ep) = ec.func.as_ref() {
            let fn_path = path_to_string(&ep.path);
            if fn_path.ends_with("Url::parse")
                && let Some(arg) = ec.args.first()
            {
                return self.resolve_paths(arg);
            }
            if matches!(
                ep.path
                    .segments
                    .last()
                    .map(|s| s.ident.to_string())
                    .as_deref(),
                Some("parse_loopback_http_url" | "parse_strict_ipv4_loopback_port_url")
            ) {
                return vec!["http://127.0.0.1/".to_string()];
            }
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
                            pushes.push(self.resolve_path_or_param(arg));
                        }
                        cursor = &mc.receiver;
                        if self.finish_alias_segments(cursor, &mut pushes) {
                            return;
                        }
                    } else if m == "extend" {
                        if let Some(arg) = mc.args.first()
                            && let Expr::Reference(r) = arg
                            && let Expr::Array(arr) = r.expr.as_ref()
                        {
                            pushes.extend(
                                arr.elems
                                    .iter()
                                    .rev()
                                    .map(|elem| self.resolve_path_or_param(elem)),
                            );
                        }
                        cursor = &mc.receiver;
                        if self.finish_alias_segments(cursor, &mut pushes) {
                            return;
                        }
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

    fn finish_alias_segments(&mut self, cursor: &Expr, pushes: &mut [Vec<String>]) -> bool {
        if let Expr::Path(ep) = cursor
            && let Some(alias) = ep.path.get_ident()
            && let Some(url_var) = self.segs_aliases.get(&alias.to_string()).cloned()
        {
            self.append_segments_to_var(&url_var, pushes);
            return true;
        }
        false
    }

    fn append_segments_to_var(&mut self, url_var: &str, pushes: &mut [Vec<String>]) {
        pushes.reverse();
        let entry = self.env.entry(url_var.to_string()).or_default();
        for segments in pushes.iter() {
            let bases = entry
                .iter()
                .map(|base| format!("{}/", base.trim_end_matches('/')))
                .collect();
            *entry = cartesian_append(bases, segments);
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
            self.set_segs_alias(ident, url_var);
            return;
        }
        if let Some((target_var, action_lits)) = extract_matches_macro_literals(&init.expr) {
            self.set_env_var(target_var, Some(action_lits));
        }
        let paths = self.resolve_paths(&init.expr);
        self.set_env_var(
            ident.clone(),
            if paths.is_empty() { None } else { Some(paths) },
        );
        let methods = self.resolve_methods(&init.expr);
        self.set_methods_var(
            ident,
            if methods.is_empty() {
                None
            } else {
                Some(methods)
            },
        );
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
            | "send_json"
            | "send_agent_config_url" => {
                if let (Some(m_arg), Some(u_arg)) = (mc.args.iter().next(), mc.args.iter().nth(1)) {
                    let methods = self.resolve_methods(m_arg);
                    let paths = self.resolve_paths(u_arg);
                    if !methods.is_empty() && !paths.is_empty() {
                        self.record_call(line, methods, paths);
                    }
                }
            }
            "send_agent_config_path"
            | "connector_send_json"
            | "send_json_path"
            | "personal_send_json" => {
                if let (Some(m_arg), Some(p_arg)) = (mc.args.iter().next(), mc.args.iter().nth(1)) {
                    let methods = self.resolve_methods(m_arg);
                    let paths = self.resolve_paths(p_arg);
                    if !methods.is_empty() && !paths.is_empty() {
                        self.record_call(line, methods, paths);
                    }
                }
            }
            "parity_bot_json" => {
                if let (Some(m_arg), Some(_bot_arg), Some(tail_arg)) = (
                    mc.args.iter().next(),
                    mc.args.iter().nth(1),
                    mc.args.iter().nth(2),
                ) {
                    let methods = self.resolve_methods(m_arg);
                    if !methods.is_empty() {
                        let paths = self.resolve_bot_scoped_tail_paths(tail_arg);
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
                    let mut suffix = String::new();
                    if !matches!(room_arg, Expr::Path(p) if p.path.is_ident("None")) {
                        suffix.push_str("/{param}");
                    }
                    if let Some(tail_segs) = extract_str_slice_literal(tail_arg) {
                        for seg in tail_segs {
                            suffix.push('/');
                            suffix.push_str(&seg);
                        }
                    }
                    if !methods.is_empty() {
                        self.record_call(
                            line,
                            methods,
                            vec![
                                format!("api/rooms{suffix}"),
                                format!("api/bots/rooms{suffix}"),
                            ],
                        );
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
            "post_json"
            | "post_url_json"
            | "post_url_json_with_timeout"
            | "bots_send_import_preview" => {
                if let Some(target) = mc.args.first() {
                    let paths = self.resolve_paths(target);
                    if !paths.is_empty() {
                        self.record_call(line, vec!["POST".to_string()], paths);
                    }
                }
            }
            "get" | "post" | "put" | "delete" | "patch" => {
                if mc.args.len() == 1
                    && is_http_client_receiver(&mc.receiver)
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
    fn visit_item(&mut self, item: &'ast Item) {
        if has_test_or_cfg_test_attr(item_attrs(item)) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if has_test_or_cfg_test_attr(expr_attrs(expr)) {
            return;
        }
        visit::visit_expr(self, expr);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.scope_stack.push(ScopeFrame::default());
        visit::visit_block(self, block);
        self.pop_scope();
    }

    fn visit_expr_for_loop(&mut self, for_loop: &'ast ExprForLoop) {
        if has_test_or_cfg_test_attr(&for_loop.attrs) {
            return;
        }
        self.visit_expr(&for_loop.expr);
        self.scope_stack.push(ScopeFrame::default());
        if let Some((ident, vals)) = extract_for_loop_str_binding(&for_loop.pat, &for_loop.expr) {
            self.set_env_var(ident, Some(vals));
        }
        self.visit_block(&for_loop.body);
        self.pop_scope();
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::Local(local) => {
                if has_test_or_cfg_test_attr(&local.attrs) {
                    return;
                }
                self.handle_let(local);
            }
            Stmt::Expr(expr, _) => {
                if has_test_or_cfg_test_attr(expr_attrs(expr)) {
                    return;
                }
                self.check_path_segments_push(expr);
            }
            Stmt::Item(item) if has_test_or_cfg_test_attr(item_attrs(item)) => return,
            _ => {}
        }
        visit::visit_stmt(self, stmt);
    }

    fn visit_expr_method_call(&mut self, mc: &'ast ExprMethodCall) {
        self.cur_col = mc.span().start().column;
        self.inspect_send_call(mc);
        visit::visit_expr_method_call(self, mc);
    }

    fn visit_expr_call(&mut self, ec: &'ast ExprCall) {
        self.cur_col = ec.span().start().column;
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

fn is_http_client_receiver(mut expr: &Expr) -> bool {
    loop {
        match expr {
            Expr::Reference(r) => expr = &r.expr,
            Expr::Paren(p) => expr = &p.expr,
            Expr::MethodCall(mc) => {
                let m = mc.method.to_string();
                if m == "clone" && mc.args.is_empty() {
                    expr = &mc.receiver;
                    continue;
                }
                return m == "http" || m == "client" || m == "http_client";
            }
            Expr::Field(ef) => {
                if let syn::Member::Named(ident) = &ef.member {
                    let name = ident.to_string();
                    return name == "http" || name == "client" || name == "http_client";
                }
                return false;
            }
            Expr::Path(ep) => {
                return ep.path.segments.last().is_some_and(|s| {
                    let name = s.ident.to_string();
                    name == "http" || name == "client" || name == "http_client"
                });
            }
            _ => return false,
        }
    }
}

fn extract_for_loop_str_binding(pat: &Pat, expr: &Expr) -> Option<(String, Vec<String>)> {
    let mut cursor = expr;
    let mut enumerated = false;
    loop {
        match cursor {
            Expr::Reference(r) => cursor = &r.expr,
            Expr::Paren(p) => cursor = &p.expr,
            Expr::MethodCall(mc) if mc.args.is_empty() => {
                let m = mc.method.to_string();
                if m == "enumerate" {
                    enumerated = true;
                    cursor = &mc.receiver;
                } else if m == "iter" || m == "into_iter" {
                    cursor = &mc.receiver;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    let vals = extract_str_slice_literal(cursor)?;
    if vals.is_empty() {
        return None;
    }
    let ident = if enumerated {
        match pat {
            Pat::Tuple(pt) => pt.elems.iter().nth(1).and_then(extract_pat_ident)?,
            _ => return None,
        }
    } else {
        extract_pat_ident(pat)?
    };
    Some((ident, vals))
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

fn str_slice_array(expr: &Expr) -> Option<&syn::ExprArray> {
    match expr {
        Expr::Reference(r) => str_slice_array(&r.expr),
        Expr::Array(arr) => Some(arr),
        _ => None,
    }
}

fn extract_str_slice_literal(expr: &Expr) -> Option<Vec<String>> {
    let arr = str_slice_array(expr)?;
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

pub(crate) fn extract_pat_ident(pat: &Pat) -> Option<String> {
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

fn is_local_relative_api_path(raw: &str) -> bool {
    raw == "api" || raw == "/api" || raw.starts_with("api/") || raw.starts_with("/api/")
}

fn normalize_rust_local_api_path(raw: &str) -> Option<String> {
    let clean = raw.trim().split(['?', '#']).next().unwrap_or("").trim();
    if clean.is_empty() {
        return None;
    }
    if is_local_relative_api_path(clean) {
        return normalize_api_path(clean);
    }
    if let Some(path) = strip_loopback_http_origin(clean)
        && (path == "/api" || path.starts_with("/api/"))
    {
        return normalize_api_path(path);
    }
    None
}

fn has_url_scheme_or_protocol_relative(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.starts_with("//") {
        return true;
    }
    let Some(idx) = trimmed.find("://") else {
        return false;
    };
    let scheme = &trimmed[..idx];
    let mut bytes = scheme.bytes();
    matches!(bytes.next(), Some(b) if b.is_ascii_alphabetic())
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn url_origin_prefix(base: &str) -> Option<&str> {
    let trimmed = base.trim();
    let scheme_end = if let Some(rest) = trimmed.strip_prefix("//") {
        let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        return Some(&trimmed[..2 + auth_end]);
    } else {
        trimmed.find("://")? + 3
    };
    let rest = &trimmed[scheme_end..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&trimmed[..scheme_end + auth_end])
}

fn join_url_strings(base: &str, rel: &str) -> String {
    let rel_trimmed = rel.trim();
    if has_url_scheme_or_protocol_relative(rel_trimmed) {
        return rel_trimmed.to_string();
    }
    let base_clean = base.trim().split(['?', '#']).next().unwrap_or("");
    if rel_trimmed.starts_with('/') {
        if let Some(origin) = url_origin_prefix(base_clean) {
            return format!("{origin}{rel_trimmed}");
        }
        if is_local_relative_api_path(base_clean) {
            return rel_trimmed.to_string();
        }
        return format!("{}{rel_trimmed}", base_clean.trim_end_matches('/'));
    }
    if base_clean.ends_with('/') {
        return format!("{base_clean}{rel_trimmed}");
    }
    if let Some(origin) = url_origin_prefix(base_clean) {
        if base_clean.len() == origin.len() {
            return format!("{base_clean}/{rel_trimmed}");
        }
        let path = &base_clean[origin.len()..];
        let prefix_len = path.rfind('/').map_or(0, |idx| idx + 1);
        return format!("{origin}{}{rel_trimmed}", &path[..prefix_len]);
    }
    if is_local_relative_api_path(base_clean) {
        let prefix_len = base_clean.rfind('/').map_or(0, |idx| idx + 1);
        return format!("{}{rel_trimmed}", &base_clean[..prefix_len]);
    }
    format!("{base_clean}/{rel_trimmed}")
}

fn strip_loopback_http_origin(raw: &str) -> Option<&str> {
    let rest = raw
        .get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("http://"))
        .map(|_| &raw[7..])?;
    let (authority, path) = rest.split_at(rest.find('/')?);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        let end = after_bracket.find(']')?;
        let ipv6 = &after_bracket[..end];
        let tail = &after_bracket[end + 1..];
        if !tail.is_empty() && !is_valid_port_suffix(tail) {
            return None;
        }
        ipv6
    } else if let Some((h, port)) = authority.rsplit_once(':') {
        if !is_valid_port(port) {
            return None;
        }
        h
    } else {
        authority
    };
    if matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    ) {
        Some(path)
    } else {
        None
    }
}

fn is_valid_port(port: &str) -> bool {
    port == "{param}" || port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_valid_port_suffix(tail: &str) -> bool {
    tail.strip_prefix(':').is_some_and(is_valid_port)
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
