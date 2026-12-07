use std::collections::{BTreeMap, BTreeSet};

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprLit, ExprMacro, ExprMethodCall, Item, Lit, Local, Pat, Stmt};

use crate::wiring_inventory::{ClientHttpCall, normalize_api_path};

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
