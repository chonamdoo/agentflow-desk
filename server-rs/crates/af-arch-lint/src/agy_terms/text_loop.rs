use std::collections::{BTreeMap, BTreeSet};

use syn::parse::Parser;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprGroup, ExprIf, ExprLit, ExprMatch, ExprParen,
    ExprStruct, ExprUnary, File, ImplItem, Item, Lit, Local, Macro, Member, Pat, PatParen, PatPath,
    PatReference, PatType, Path, Stmt, TraitItem, Type, UnOp, UseTree, Visibility,
};

use super::Emitter;
use super::checks::{collect_ts, lit_str, ln, mac_exprs, segs, unwrap_e};
use super::patterns::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GuardKind {
    NonMcpGuard,
    McpBranch,
}

fn unwrap_parens(mut e: &Expr) -> &Expr {
    while let Expr::Group(ExprGroup { expr, .. }) | Expr::Paren(ExprParen { expr, .. }) = e {
        e = expr;
    }
    e
}

fn unwrap_pat_ty(mut p: &Pat) -> &Pat {
    while let Pat::Type(PatType { pat, .. })
    | Pat::Paren(PatParen { pat, .. })
    | Pat::Reference(PatReference { pat, .. }) = p
    {
        p = pat;
    }
    p
}

fn unwrap_single_expr_block(mut e: &Expr) -> &Expr {
    loop {
        e = unwrap_parens(e);
        if let Expr::Block(b) = e
            && b.block.stmts.len() == 1
            && let Stmt::Expr(inner, None) = &b.block.stmts[0]
        {
            e = inner;
            continue;
        }
        return e;
    }
}

fn path_ends(p: &Path, suffix: &[&str]) -> bool {
    let s = segs(p);
    s.len() >= suffix.len()
        && s[s.len() - suffix.len()..]
            .iter()
            .zip(suffix)
            .all(|(a, b)| a == b)
}

fn expr_path_ends(e: &Expr, suffix: &[&str]) -> bool {
    matches!(unwrap_e(e), Expr::Path(p) if path_ends(&p.path, suffix))
}

fn parser_allowlisted_path(sym: &str) -> Option<&'static str> {
    match sym {
        PARSE_SUBAGENT_PLAN => Some(BOT_CHAT_RUNNER_PATH),
        PARSE_ROOM_RESPONSE => Some(ROOM_RUNNER_PATH),
        _ => None,
    }
}

fn parser_short_name(sym: &str) -> &'static str {
    match sym {
        PARSE_SUBAGENT_PLAN => "bot_chat_runner.rs",
        PARSE_ROOM_RESPONSE => "room_runner.rs",
        _ => "",
    }
}

fn canonical_parser(sym: &str) -> Option<&'static str> {
    match sym {
        PARSE_SUBAGENT_PLAN => Some(PARSE_SUBAGENT_PLAN),
        PARSE_ROOM_RESPONSE => Some(PARSE_ROOM_RESPONSE),
        _ => None,
    }
}

fn collect_pat_idents(pat: &Pat, out: &mut Vec<String>) {
    match pat {
        Pat::Ident(pi) => {
            out.push(pi.ident.to_string());
            if let Some((_, sub)) = &pi.subpat {
                collect_pat_idents(sub, out);
            }
        }
        Pat::Or(p) => p.cases.iter().for_each(|c| collect_pat_idents(c, out)),
        Pat::Paren(p) => collect_pat_idents(&p.pat, out),
        Pat::Reference(p) => collect_pat_idents(&p.pat, out),
        Pat::Slice(p) => p.elems.iter().for_each(|e| collect_pat_idents(e, out)),
        Pat::Struct(p) => p
            .fields
            .iter()
            .for_each(|f| collect_pat_idents(&f.pat, out)),
        Pat::Tuple(p) => p.elems.iter().for_each(|e| collect_pat_idents(e, out)),
        Pat::TupleStruct(p) => p.elems.iter().for_each(|e| collect_pat_idents(e, out)),
        Pat::Type(p) => collect_pat_idents(&p.pat, out),
        _ => {}
    }
}

#[derive(Default)]
struct ExprScan {
    has_disallowed_op_or_const: bool,
    mentions_agy: bool,
}

impl<'ast> Visit<'ast> for ExprScan {
    fn visit_expr(&mut self, e: &'ast Expr) {
        match e {
            Expr::Unary(ExprUnary {
                op: UnOp::Not(_), ..
            }) => self.has_disallowed_op_or_const = true,
            Expr::Binary(b) if matches!(b.op, BinOp::Ne(_) | BinOp::And(_) | BinOp::Or(_)) => {
                self.has_disallowed_op_or_const = true;
            }
            Expr::Path(ep) => {
                let s = segs(&ep.path);
                if (s.len() >= 2
                    && s[s.len() - 2] == "SupportedProvider"
                    && s[s.len() - 1] != "from_id")
                    || s.last().is_some_and(|x| x == "ResponseTags")
                {
                    self.has_disallowed_op_or_const = true;
                }
                if path_ends(&ep.path, &["SupportedProvider", "Agy"])
                    || path_ends(&ep.path, &["BotRouting", "DeskMcpTools"])
                {
                    self.mentions_agy = true;
                }
            }
            Expr::Lit(el) => {
                if let Some((s, _)) = lit_str(&el.lit) {
                    if matches!(s.as_str(), "agy" | "antigravity") {
                        self.mentions_agy = true;
                    }
                    self.has_disallowed_op_or_const = true;
                } else if matches!(el.lit, Lit::Bool(_) | Lit::Char(_)) {
                    self.has_disallowed_op_or_const = true;
                }
            }
            Expr::Macro(m) => {
                self.has_disallowed_op_or_const = true;
                if let Some(es) = mac_exprs(&m.mac) {
                    es.iter().for_each(|x| self.visit_expr(x));
                    return;
                }
                let (mut strs, mut ids) = (Vec::new(), Vec::new());
                collect_ts(m.mac.tokens.clone(), &mut strs, &mut ids);
                if ids
                    .iter()
                    .any(|(id, _)| matches!(id.as_str(), "Agy" | "DeskMcpTools"))
                    || strs
                        .iter()
                        .any(|(s, _)| matches!(s.as_str(), "agy" | "antigravity"))
                {
                    self.mentions_agy = true;
                }
                return;
            }
            _ => {}
        }
        visit::visit_expr(self, e);
    }
}

fn scan_cond(e: &Expr) -> ExprScan {
    let mut s = ExprScan::default();
    s.visit_expr(e);
    s
}

#[derive(Default)]
struct PatScan {
    mentions_agy: bool,
}

impl<'ast> Visit<'ast> for PatScan {
    fn visit_pat(&mut self, p: &'ast Pat) {
        match p {
            Pat::Path(PatPath { path, .. }) => {
                if path_ends(path, &["SupportedProvider", "Agy"])
                    || path_ends(path, &["BotRouting", "DeskMcpTools"])
                {
                    self.mentions_agy = true;
                }
            }
            Pat::Lit(el) => {
                if let Some((s, _)) = lit_str(&el.lit)
                    && matches!(s.as_str(), "agy" | "antigravity")
                {
                    self.mentions_agy = true;
                }
            }
            _ => {}
        }
        visit::visit_pat(self, p);
    }
}

fn pat_mentions_agy(p: &Pat) -> bool {
    let mut s = PatScan::default();
    s.visit_pat(p);
    s.mentions_agy
}

fn is_non_const_from_id_arg(e: &Expr) -> bool {
    let u = unwrap_e(e);
    if scan_cond(u).has_disallowed_op_or_const {
        return false;
    }
    match u {
        Expr::Path(p) => {
            let last = p.path.segments.last().map(|s| s.ident.to_string());
            !last.is_some_and(|id| {
                id.chars().any(|c| c.is_ascii_uppercase())
                    && id
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit())
            })
        }
        Expr::Field(_) | Expr::MethodCall(_) => true,
        _ => false,
    }
}

fn is_valid_routing_operand(e: &Expr) -> bool {
    let u = unwrap_parens(e);
    if scan_cond(u).has_disallowed_op_or_const || expr_path_ends(u, &["BotRouting", "DeskMcpTools"])
    {
        return false;
    }
    matches!(u, Expr::Path(_) | Expr::Field(_) | Expr::MethodCall(_))
}

fn is_routing_eq_target(e: &Expr, target: &[&str]) -> bool {
    let u = unwrap_parens(e);
    let Expr::Binary(b) = u else {
        return false;
    };
    if !matches!(b.op, BinOp::Eq(_)) {
        return false;
    }
    (expr_path_ends(&b.right, target) && is_valid_routing_operand(&b.left))
        || (expr_path_ends(&b.left, target) && is_valid_routing_operand(&b.right))
}

fn is_trusted_mcp_flag_init(e: &Expr) -> bool {
    if scan_cond(e).has_disallowed_op_or_const {
        return false;
    }
    let u = unwrap_parens(e);
    if is_routing_eq_target(u, &["BotRouting", "DeskMcpTools"]) {
        return true;
    }
    if let Expr::MethodCall(mc) = u
        && mc.method == "is_ok_and"
        && mc.args.len() == 1
        && let Expr::Call(recv_call) = unwrap_parens(&mc.receiver)
        && let Expr::Path(recv_p) = unwrap_parens(&recv_call.func)
        && path_ends(&recv_p.path, &["SupportedProvider", "from_id"])
        && recv_call.args.len() == 1
        && is_non_const_from_id_arg(&recv_call.args[0])
        && let Expr::Closure(cl) = unwrap_parens(&mc.args[0])
        && cl.inputs.len() == 1
        && matches!(unwrap_pat_ty(&cl.inputs[0]), Pat::Ident(pi) if pi.ident != "_")
    {
        let body = unwrap_single_expr_block(&cl.body);
        return is_routing_eq_target(body, &["BotRouting", "DeskMcpTools"]);
    }
    false
}

#[derive(Default)]
struct FnScope {
    frames: Vec<BTreeMap<String, bool>>,
}

impl FnScope {
    fn new() -> Self {
        Self {
            frames: vec![BTreeMap::new()],
        }
    }

    fn lookup(&self, id: &str) -> bool {
        self.frames
            .iter()
            .rev()
            .find_map(|f| f.get(id).copied())
            .unwrap_or(false)
    }

    fn set_in_top(&mut self, id: String, val: bool) {
        if let Some(top) = self.frames.last_mut() {
            top.insert(id, val);
        }
    }

    fn invalidate(&mut self, id: &str) {
        for f in &mut self.frames {
            if let Some(v) = f.get_mut(id) {
                *v = false;
            }
        }
        if let Some(top) = self.frames.last_mut() {
            top.insert(id.to_string(), false);
        }
    }
}

struct CallsiteWalker<'a> {
    path: &'a str,
    em: &'a mut Emitter,
    fn_scopes: Vec<FnScope>,
    use_frames: Vec<BTreeMap<String, &'static str>>,
    guards: Vec<GuardKind>,
}

impl CallsiteWalker<'_> {
    fn emit(&mut self, line: usize, msg: &str) {
        self.em.emit(self.path, line, msg);
    }

    fn resolve_parser(&self, name: &str) -> Option<&'static str> {
        canonical_parser(name).or_else(|| {
            self.use_frames
                .iter()
                .rev()
                .find_map(|f| f.get(name).copied())
        })
    }

    fn is_mcp_flag(&self, id: &str) -> bool {
        self.fn_scopes.last().is_some_and(|s| s.lookup(id))
    }

    fn invalidate_pat(&mut self, pat: &Pat) {
        let mut ids = Vec::new();
        collect_pat_idents(pat, &mut ids);
        if let Some(s) = self.fn_scopes.last_mut() {
            for id in ids {
                s.set_in_top(id, false);
            }
        }
    }

    fn is_guarded_non_mcp(&self) -> bool {
        self.guards.contains(&GuardKind::NonMcpGuard)
            && !self.guards.contains(&GuardKind::McpBranch)
    }

    fn with_isolated_scope(&mut self, reset_fn_scopes: bool, f: impl FnOnce(&mut Self)) {
        let saved_guards = std::mem::take(&mut self.guards);
        let saved_fns = reset_fn_scopes.then(|| std::mem::take(&mut self.fn_scopes));
        f(self);
        if let Some(fns) = saved_fns {
            self.fn_scopes = fns;
        }
        self.guards = saved_guards;
    }

    fn check_fn_visibility(&mut self, sig: &syn::Signature, vis: Option<&Visibility>) {
        let name = sig.ident.to_string();
        if canonical_parser(&name).is_some()
            && !vis.is_some_and(|v| matches!(v, Visibility::Inherited))
        {
            self.emit(ln(sig.fn_token.span), MSG_T3_VISIBILITY);
        }
    }

    fn walk_use_tree(&mut self, tree: &UseTree) {
        match tree {
            UseTree::Path(p) => self.walk_use_tree(&p.tree),
            UseTree::Group(g) => g.items.iter().for_each(|i| self.walk_use_tree(i)),
            UseTree::Name(n) => {
                let s = n.ident.to_string();
                if let Some(orig) = canonical_parser(&s) {
                    self.emit(
                        ln(n.ident.span()),
                        &format!("importing or re-exporting {orig} is forbidden (T3)"),
                    );
                }
            }
            UseTree::Rename(r) => {
                let s = r.ident.to_string();
                let alias = r.rename.to_string();
                if let Some(orig) = canonical_parser(&s) {
                    self.emit(
                        ln(r.ident.span()),
                        &format!("importing or re-exporting {orig} is forbidden (T3)"),
                    );
                    if let Some(top) = self.use_frames.last_mut() {
                        top.insert(alias, orig);
                    }
                } else if let Some(orig) = canonical_parser(&alias) {
                    self.emit(
                        ln(r.rename.span()),
                        &format!("importing or re-exporting {orig} is forbidden (T3)"),
                    );
                }
            }
            UseTree::Glob(_) => {}
        }
    }

    fn enter_fn(
        &mut self,
        sig: &syn::Signature,
        attrs: &[Attribute],
        vis: Option<&Visibility>,
        b: &Block,
    ) {
        if super::has_cfg_test(attrs) {
            return;
        }
        self.check_fn_visibility(sig, vis);
        self.with_isolated_scope(false, |w| {
            w.fn_scopes.push(FnScope::new());
            w.visit_block(b);
            w.fn_scopes.pop();
        });
    }

    fn handle_direct_call(&mut self, sym: &'static str, line: usize) {
        let Some(allow_path) = parser_allowlisted_path(sym) else {
            return;
        };
        if self.path != allow_path {
            let short = parser_short_name(sym);
            self.emit(
                line,
                &format!(
                    "{sym} may only be called in {short} behind a non-agy BotRouting guard (T3)"
                ),
            );
        } else if !self.is_guarded_non_mcp() {
            self.emit(
                line,
                &format!("{sym} call can reach an agy/DeskMcpTools branch (T3)"),
            );
        }
    }

    fn classify_if_cond(&self, cond: &Expr) -> (Option<GuardKind>, Option<GuardKind>) {
        let u = unwrap_parens(cond);
        if let Expr::Path(ep) = u
            && ep.qself.is_none()
            && ep.path.segments.len() == 1
        {
            let id = ep.path.segments[0].ident.to_string();
            if self.is_mcp_flag(&id) {
                return (Some(GuardKind::McpBranch), Some(GuardKind::NonMcpGuard));
            }
        }
        if let Expr::Unary(ExprUnary {
            op: UnOp::Not(_),
            expr,
            ..
        }) = u
            && let Expr::Path(ep) = unwrap_parens(expr)
            && ep.qself.is_none()
            && ep.path.segments.len() == 1
        {
            let id = ep.path.segments[0].ident.to_string();
            if self.is_mcp_flag(&id) {
                return (Some(GuardKind::NonMcpGuard), Some(GuardKind::McpBranch));
            }
        }
        if is_trusted_mcp_flag_init(u) {
            return (Some(GuardKind::McpBranch), Some(GuardKind::NonMcpGuard));
        }
        if is_routing_eq_target(u, &["BotRouting", "ResponseTags"]) {
            return (Some(GuardKind::NonMcpGuard), Some(GuardKind::McpBranch));
        }
        if scan_cond(u).mentions_agy {
            return (Some(GuardKind::McpBranch), None);
        }
        (None, None)
    }

    fn scan_macro_tokens(&mut self, mac: &Macro, is_item: bool) {
        if is_item && let Ok(f) = syn::parse2::<File>(mac.tokens.clone()) {
            self.visit_file(&f);
        } else if let Some(es) = mac_exprs(mac) {
            es.iter().for_each(|e| self.visit_expr(e));
        } else if let Ok(ss) = Block::parse_within.parse2(mac.tokens.clone()) {
            ss.iter().for_each(|s| self.visit_stmt(s));
        } else {
            let (mut strs, mut ids) = (Vec::new(), Vec::new());
            collect_ts(mac.tokens.clone(), &mut strs, &mut ids);
            for (id, line) in ids {
                if let Some(sym) = self.resolve_parser(&id) {
                    self.emit(
                        line,
                        &format!("referencing {sym} as a value or alias is forbidden (T3)"),
                    );
                }
            }
        }
    }

    fn visit_match_arm(&mut self, arm: &Arm, scrutinee_valid: bool, scrutinee_agy: bool) {
        if super::has_cfg_test(&arm.attrs) {
            return;
        }
        let pushed = if let Some(fs) = self.fn_scopes.last_mut() {
            fs.frames.push(BTreeMap::new());
            true
        } else {
            false
        };
        self.invalidate_pat(&arm.pat);
        let pat_agy = pat_mentions_agy(&arm.pat);
        let guard_agy = arm
            .guard
            .as_ref()
            .is_some_and(|(_, g)| scan_cond(g).mentions_agy);
        let arm_guard = if scrutinee_agy || pat_agy || guard_agy {
            Some(GuardKind::McpBranch)
        } else if scrutinee_valid
            && arm.guard.is_none()
            && matches!(unwrap_pat_ty(&arm.pat), Pat::Path(pp) if path_ends(&pp.path, &["BotRouting", "ResponseTags"]))
        {
            Some(GuardKind::NonMcpGuard)
        } else {
            None
        };
        if let Some((_, g)) = &arm.guard {
            self.visit_expr(g);
        }
        if let Some(gk) = arm_guard {
            self.guards.push(gk);
        }
        self.visit_expr(&arm.body);
        if arm_guard.is_some() {
            self.guards.pop();
        }
        if pushed && let Some(fs) = self.fn_scopes.last_mut() {
            fs.frames.pop();
        }
    }
}

impl<'ast> Visit<'ast> for CallsiteWalker<'_> {
    fn visit_block(&mut self, b: &'ast Block) {
        let pushed_fn = self.fn_scopes.is_empty();
        if pushed_fn {
            self.fn_scopes.push(FnScope::new());
        } else if let Some(fs) = self.fn_scopes.last_mut() {
            fs.frames.push(BTreeMap::new());
        }
        self.use_frames.push(BTreeMap::new());
        for stmt in &b.stmts {
            if let Stmt::Item(Item::Use(u)) = stmt
                && !super::has_cfg_test(&u.attrs)
            {
                self.walk_use_tree(&u.tree);
            }
        }
        visit::visit_block(self, b);
        self.use_frames.pop();
        if pushed_fn {
            self.fn_scopes.pop();
        } else if let Some(fs) = self.fn_scopes.last_mut() {
            fs.frames.pop();
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(m) if super::has_cfg_test(&m.attrs) => {}
            Item::Mod(m) => {
                self.with_isolated_scope(true, |w| {
                    w.use_frames.push(BTreeMap::new());
                    visit::visit_item_mod(w, m);
                    w.use_frames.pop();
                });
            }
            Item::Impl(im) if super::has_cfg_test(&im.attrs) => {}
            Item::Trait(tr) if super::has_cfg_test(&tr.attrs) => {}
            Item::Const(c) if super::has_cfg_test(&c.attrs) => {}
            Item::Static(s) if super::has_cfg_test(&s.attrs) => {}
            Item::Impl(_) | Item::Trait(_) | Item::Const(_) | Item::Static(_) => {
                self.with_isolated_scope(true, |w| visit::visit_item(w, item));
            }
            Item::Use(u) if !super::has_cfg_test(&u.attrs) => self.walk_use_tree(&u.tree),
            Item::Use(_) => {}
            Item::Fn(f) => self.enter_fn(&f.sig, &f.attrs, Some(&f.vis), &f.block),
            Item::Macro(m) if !super::has_cfg_test(&m.attrs) => {
                self.scan_macro_tokens(&m.mac, true);
            }
            Item::Macro(_) => {}
            _ => visit::visit_item(self, item),
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        match item {
            ImplItem::Const(c) if super::has_cfg_test(&c.attrs) => {}
            ImplItem::Const(_) => {
                self.with_isolated_scope(true, |w| visit::visit_impl_item(w, item))
            }
            ImplItem::Fn(f) => self.enter_fn(&f.sig, &f.attrs, Some(&f.vis), &f.block),
            ImplItem::Macro(m) if !super::has_cfg_test(&m.attrs) => {
                self.scan_macro_tokens(&m.mac, true);
            }
            ImplItem::Macro(_) => {}
            _ => visit::visit_impl_item(self, item),
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        match item {
            TraitItem::Const(c) if super::has_cfg_test(&c.attrs) => {}
            TraitItem::Const(_) => {
                self.with_isolated_scope(true, |w| visit::visit_trait_item(w, item));
            }
            TraitItem::Fn(f) if !super::has_cfg_test(&f.attrs) => {
                self.check_fn_visibility(&f.sig, None);
                if let Some(b) = &f.default {
                    self.enter_fn(&f.sig, &f.attrs, None, b);
                }
            }
            TraitItem::Fn(_) => {}
            _ => visit::visit_trait_item(self, item),
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::Local(l) if super::has_cfg_test(&l.attrs) => {}
            Stmt::Macro(m) if !super::has_cfg_test(&m.attrs) => {
                self.scan_macro_tokens(&m.mac, false);
            }
            Stmt::Macro(_) => {}
            _ => visit::visit_stmt(self, stmt),
        }
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if super::has_cfg_test(&local.attrs) {
            return;
        }
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
        }
        let trusted_ident = match (unwrap_pat_ty(&local.pat), &local.init) {
            (Pat::Ident(pi), Some(init))
                if pi.mutability.is_none()
                    && pi.by_ref.is_none()
                    && pi.subpat.is_none()
                    && is_trusted_mcp_flag_init(&init.expr) =>
            {
                Some(pi.ident.to_string())
            }
            _ => None,
        };
        self.invalidate_pat(&local.pat);
        if let Some(name) = trusted_ident
            && let Some(fs) = self.fn_scopes.last_mut()
        {
            fs.set_in_top(name, true);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let attrs: &[Attribute] = match expr {
            Expr::Array(x) => &x.attrs,
            Expr::Block(x) => &x.attrs,
            Expr::Call(x) => &x.attrs,
            Expr::Closure(x) => &x.attrs,
            Expr::Field(x) => &x.attrs,
            Expr::ForLoop(x) => &x.attrs,
            Expr::If(x) => &x.attrs,
            Expr::Let(x) => &x.attrs,
            Expr::Macro(x) => &x.attrs,
            Expr::Match(x) => &x.attrs,
            Expr::MethodCall(x) => &x.attrs,
            Expr::Path(x) => &x.attrs,
            Expr::Return(x) => &x.attrs,
            Expr::Struct(x) => &x.attrs,
            _ => &[],
        };
        if super::has_cfg_test(attrs) {
            return;
        }
        match expr {
            Expr::Macro(m) => self.scan_macro_tokens(&m.mac, false),
            Expr::Assign(a) => {
                if let Expr::Path(p) = unwrap_e(&a.left)
                    && p.qself.is_none()
                    && p.path.segments.len() == 1
                    && let Some(fs) = self.fn_scopes.last_mut()
                {
                    fs.invalidate(&p.path.segments[0].ident.to_string());
                }
                visit::visit_expr_assign(self, a);
            }
            Expr::Binary(b)
                if matches!(
                    b.op,
                    BinOp::BitAndAssign(_) | BinOp::BitOrAssign(_) | BinOp::BitXorAssign(_)
                ) =>
            {
                if let Expr::Path(p) = unwrap_e(&b.left)
                    && p.qself.is_none()
                    && p.path.segments.len() == 1
                    && let Some(fs) = self.fn_scopes.last_mut()
                {
                    fs.invalidate(&p.path.segments[0].ident.to_string());
                }
                visit::visit_expr_binary(self, b);
            }
            Expr::Closure(cl) => {
                self.with_isolated_scope(false, |w| {
                    let pushed = if let Some(fs) = w.fn_scopes.last_mut() {
                        fs.frames.push(BTreeMap::new());
                        true
                    } else {
                        false
                    };
                    for input in &cl.inputs {
                        w.invalidate_pat(input);
                    }
                    w.visit_expr(&cl.body);
                    if pushed && let Some(fs) = w.fn_scopes.last_mut() {
                        fs.frames.pop();
                    }
                });
            }
            Expr::ForLoop(fl) => {
                self.visit_expr(&fl.expr);
                let pushed = if let Some(fs) = self.fn_scopes.last_mut() {
                    fs.frames.push(BTreeMap::new());
                    true
                } else {
                    false
                };
                self.invalidate_pat(&fl.pat);
                self.visit_block(&fl.body);
                if pushed && let Some(fs) = self.fn_scopes.last_mut() {
                    fs.frames.pop();
                }
            }
            Expr::While(ew) => {
                self.visit_expr(&ew.cond);
                let pushed_let = if let Expr::Let(el) = unwrap_parens(&ew.cond)
                    && let Some(fs) = self.fn_scopes.last_mut()
                {
                    fs.frames.push(BTreeMap::new());
                    let mut ids = Vec::new();
                    collect_pat_idents(&el.pat, &mut ids);
                    for id in ids {
                        fs.set_in_top(id, false);
                    }
                    true
                } else {
                    false
                };
                self.visit_block(&ew.body);
                if pushed_let && let Some(fs) = self.fn_scopes.last_mut() {
                    fs.frames.pop();
                }
            }
            Expr::If(ExprIf {
                cond,
                then_branch,
                else_branch,
                ..
            }) => {
                self.visit_expr(cond);
                let (then_g, else_g) = self.classify_if_cond(cond);
                let pushed_let = if let Expr::Let(el) = unwrap_parens(cond)
                    && let Some(fs) = self.fn_scopes.last_mut()
                {
                    fs.frames.push(BTreeMap::new());
                    let mut ids = Vec::new();
                    collect_pat_idents(&el.pat, &mut ids);
                    for id in ids {
                        fs.set_in_top(id, false);
                    }
                    true
                } else {
                    false
                };
                if let Some(gk) = then_g {
                    self.guards.push(gk);
                }
                self.visit_block(then_branch);
                if then_g.is_some() {
                    self.guards.pop();
                }
                if pushed_let && let Some(fs) = self.fn_scopes.last_mut() {
                    fs.frames.pop();
                }
                if let Some((_, eb)) = else_branch {
                    if let Some(gk) = else_g {
                        self.guards.push(gk);
                    }
                    self.visit_expr(eb);
                    if else_g.is_some() {
                        self.guards.pop();
                    }
                }
            }
            Expr::Match(ExprMatch { expr, arms, .. }) => {
                self.visit_expr(expr);
                let scrutinee_valid = is_valid_routing_operand(expr);
                let scrutinee_agy = scan_cond(expr).mentions_agy;
                for arm in arms {
                    self.visit_match_arm(arm, scrutinee_valid, scrutinee_agy);
                }
            }
            Expr::Call(call) => {
                if let Expr::Path(p) = unwrap_e(&call.func)
                    && let Some(last) = p.path.segments.last()
                    && let Some(sym) = self.resolve_parser(&last.ident.to_string())
                {
                    self.handle_direct_call(sym, ln(p.path.span()));
                    for arg in &call.args {
                        self.visit_expr(arg);
                    }
                    return;
                }
                visit::visit_expr_call(self, call);
            }
            Expr::MethodCall(mc) => {
                if let Some(sym) = canonical_parser(&mc.method.to_string()) {
                    self.emit(
                        ln(mc.method.span()),
                        &format!("referencing {sym} as a value or alias is forbidden (T3)"),
                    );
                }
                visit::visit_expr_method_call(self, mc);
            }
            Expr::Path(p) => {
                if let Some(last) = p.path.segments.last()
                    && let Some(sym) = self.resolve_parser(&last.ident.to_string())
                {
                    self.emit(
                        ln(p.path.span()),
                        &format!("referencing {sym} as a value or alias is forbidden (T3)"),
                    );
                }
                visit::visit_expr_path(self, p);
            }
            _ => visit::visit_expr(self, expr),
        }
    }
}

pub(crate) fn check_callsite_file(path: &str, file: &File, em: &mut Emitter) {
    let mut w = CallsiteWalker {
        path,
        em,
        fn_scopes: Vec::new(),
        use_frames: vec![BTreeMap::new()],
        guards: Vec::new(),
    };
    w.visit_file(file);
}

struct DescWalker<'a> {
    path: &'a str,
    em: &'a mut Emitter,
    bot_routing_idents: BTreeSet<String>,
    desk_mcp_idents: BTreeSet<String>,
    response_tags_idents: BTreeSet<String>,
    saw_provider_descriptor: bool,
    saw_valid_descriptor_caps: bool,
    saw_valid_standalone_caps: bool,
}

impl DescWalker<'_> {
    fn walk_use_tree(&mut self, pfx: &mut Vec<String>, tree: &UseTree) {
        match tree {
            UseTree::Path(p) => {
                pfx.push(p.ident.to_string());
                self.walk_use_tree(pfx, &p.tree);
                pfx.pop();
            }
            UseTree::Group(g) => g.items.iter().for_each(|i| self.walk_use_tree(pfx, i)),
            UseTree::Name(n) => {
                let s = n.ident.to_string();
                if s == "ResponseTags" {
                    self.response_tags_idents.insert(s);
                    self.em
                        .emit(self.path, ln(n.ident.span()), MSG_T3_DESC_RESPONSE_TAGS);
                } else if s == "DeskMcpTools" {
                    self.desk_mcp_idents.insert(s);
                }
            }
            UseTree::Rename(r) => {
                let orig = r.ident.to_string();
                let alias = r.rename.to_string();
                if orig == "ResponseTags" {
                    self.response_tags_idents.insert(alias);
                    self.em
                        .emit(self.path, ln(r.ident.span()), MSG_T3_DESC_RESPONSE_TAGS);
                } else if orig == "DeskMcpTools" {
                    self.desk_mcp_idents.insert(alias);
                } else if orig == "BotRouting" {
                    self.bot_routing_idents.insert(alias);
                }
            }
            UseTree::Glob(_) => {
                if pfx
                    .last()
                    .is_some_and(|s| self.bot_routing_idents.contains(s))
                {
                    self.desk_mcp_idents.insert("DeskMcpTools".into());
                    self.response_tags_idents.insert("ResponseTags".into());
                }
            }
        }
    }

    fn is_response_tags_path(&self, p: &Path) -> bool {
        segs(p)
            .last()
            .is_some_and(|last| last == "ResponseTags" || self.response_tags_idents.contains(last))
    }

    fn is_desk_mcp_expr(&self, e: &Expr) -> bool {
        let Expr::Path(ep) = unwrap_e(e) else {
            return false;
        };
        let s = segs(&ep.path);
        if s.len() >= 2 {
            self.bot_routing_idents.contains(&s[s.len() - 2])
                && (s[s.len() - 1] == "DeskMcpTools"
                    || self.desk_mcp_idents.contains(&s[s.len() - 1]))
        } else {
            s.len() == 1 && self.desk_mcp_idents.contains(&s[0])
        }
    }

    fn validate_caps_struct(&mut self, st: &ExprStruct) -> bool {
        if st.rest.is_some() {
            self.em
                .emit(self.path, ln(st.span()), MSG_T3_DESC_TEXT_ONLY);
            return false;
        }
        let mut ok_routing = false;
        let mut ok_text_only = false;
        let mut saw_routing = false;
        let mut saw_text_only = false;
        for fv in &st.fields {
            if super::has_cfg_test(&fv.attrs) {
                continue;
            }
            let Member::Named(id) = &fv.member else {
                continue;
            };
            if id == "bot_routing" {
                saw_routing = true;
                if self.is_desk_mcp_expr(&fv.expr) {
                    ok_routing = true;
                } else if matches!(unwrap_e(&fv.expr), Expr::Path(p) if self.is_response_tags_path(&p.path))
                {
                    self.em
                        .emit(self.path, ln(fv.expr.span()), MSG_T3_DESC_RESPONSE_TAGS);
                } else {
                    self.em
                        .emit(self.path, ln(fv.expr.span()), MSG_T3_DESC_DESK_MCP);
                }
            } else if id == "text_only_one_shot" {
                saw_text_only = true;
                if matches!(
                    unwrap_e(&fv.expr),
                    Expr::Lit(ExprLit {
                        lit: Lit::Bool(b),
                        ..
                    }) if !b.value
                ) {
                    ok_text_only = true;
                } else {
                    self.em
                        .emit(self.path, ln(fv.expr.span()), MSG_T3_DESC_TEXT_ONLY);
                }
            }
        }
        if !saw_routing {
            self.em.emit(self.path, ln(st.span()), MSG_T3_DESC_DESK_MCP);
        }
        if !saw_text_only {
            self.em
                .emit(self.path, ln(st.span()), MSG_T3_DESC_TEXT_ONLY);
        }
        ok_routing && ok_text_only
    }

    fn check_const_binding(&mut self, ident: &syn::Ident, ty: &Type, expr: &Expr) {
        let ty_name = match ty {
            Type::Path(tp) => tp.path.segments.last().map(|s| s.ident.to_string()),
            _ => None,
        };
        let is_desc = ident == "DESCRIPTOR" || ty_name.as_deref() == Some("ProviderDescriptor");
        let is_caps = matches!(
            ty_name.as_deref(),
            Some("Capabilities" | "ProviderCapabilities" | "Caps")
        );
        if is_desc {
            self.saw_provider_descriptor = true;
        }
        if (is_desc || is_caps) && !matches!(unwrap_e(expr), Expr::Struct(_)) {
            self.em
                .emit(self.path, ln(expr.span()), MSG_T3_DESC_DESK_MCP);
        }
    }

    fn check_macro(&mut self, mac: &Macro, reject_unconditionally: bool) {
        let (mut strs, mut ids) = (Vec::new(), Vec::new());
        collect_ts(mac.tokens.clone(), &mut strs, &mut ids);
        let mentions_rt = ids
            .iter()
            .any(|(id, _)| id == "ResponseTags" || self.response_tags_idents.contains(id));
        let mentions_desc = mentions_rt
            || ids.iter().any(|(id, _)| {
                matches!(
                    id.as_str(),
                    "bot_routing"
                        | "text_only_one_shot"
                        | "BotRouting"
                        | "Capabilities"
                        | "ProviderCapabilities"
                        | "ProviderDescriptor"
                        | "DESCRIPTOR"
                        | "ProviderAdapter"
                ) || self.bot_routing_idents.contains(id)
            });
        if reject_unconditionally || mentions_desc {
            let msg = if mentions_rt {
                MSG_T3_DESC_RESPONSE_TAGS
            } else {
                MSG_T3_DESC_DESK_MCP
            };
            self.em.emit(self.path, ln(mac.span()), msg);
            return;
        }
        if let Some(es) = mac_exprs(mac) {
            es.iter().for_each(|e| self.visit_expr(e));
        } else if let Ok(ss) = Block::parse_within.parse2(mac.tokens.clone()) {
            ss.iter().for_each(|s| self.visit_stmt(s));
        }
    }
}

impl<'ast> Visit<'ast> for DescWalker<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(m) if super::has_cfg_test(&m.attrs) => {}
            Item::Impl(im) if super::has_cfg_test(&im.attrs) => {}
            Item::Trait(tr) if super::has_cfg_test(&tr.attrs) => {}
            Item::Const(c) if super::has_cfg_test(&c.attrs) => {}
            Item::Static(s) if super::has_cfg_test(&s.attrs) => {}
            Item::Fn(f) if super::has_cfg_test(&f.attrs) => {}
            Item::Use(u) if !super::has_cfg_test(&u.attrs) => {
                self.walk_use_tree(&mut Vec::new(), &u.tree);
            }
            Item::Use(_) => {}
            Item::Const(c) => {
                self.check_const_binding(&c.ident, &c.ty, &c.expr);
                visit::visit_item_const(self, c);
            }
            Item::Static(s) => {
                self.check_const_binding(&s.ident, &s.ty, &s.expr);
                visit::visit_item_static(self, s);
            }
            Item::Macro(m) if !super::has_cfg_test(&m.attrs) => self.check_macro(&m.mac, true),
            Item::Macro(_) => {}
            _ => visit::visit_item(self, item),
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        match item {
            ImplItem::Const(c) if super::has_cfg_test(&c.attrs) => {}
            ImplItem::Const(c) => {
                self.check_const_binding(&c.ident, &c.ty, &c.expr);
                visit::visit_impl_item_const(self, c);
            }
            ImplItem::Fn(f) if super::has_cfg_test(&f.attrs) => {}
            ImplItem::Macro(m) if !super::has_cfg_test(&m.attrs) => self.check_macro(&m.mac, true),
            ImplItem::Macro(_) => {}
            _ => visit::visit_impl_item(self, item),
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        match item {
            TraitItem::Const(c) if super::has_cfg_test(&c.attrs) => {}
            TraitItem::Fn(f) if super::has_cfg_test(&f.attrs) => {}
            _ => visit::visit_trait_item(self, item),
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::Local(l) if super::has_cfg_test(&l.attrs) => {}
            Stmt::Macro(m) if !super::has_cfg_test(&m.attrs) => self.check_macro(&m.mac, false),
            Stmt::Macro(_) => {}
            _ => visit::visit_stmt(self, stmt),
        }
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        if let Pat::Path(pp) = pat
            && self.is_response_tags_path(&pp.path)
        {
            self.em
                .emit(self.path, ln(pp.path.span()), MSG_T3_DESC_RESPONSE_TAGS);
        }
        visit::visit_pat(self, pat);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let attrs: &[Attribute] = match expr {
            Expr::Array(x) => &x.attrs,
            Expr::Block(x) => &x.attrs,
            Expr::Call(x) => &x.attrs,
            Expr::Field(x) => &x.attrs,
            Expr::If(x) => &x.attrs,
            Expr::Let(x) => &x.attrs,
            Expr::Macro(x) => &x.attrs,
            Expr::Match(x) => &x.attrs,
            Expr::MethodCall(x) => &x.attrs,
            Expr::Path(x) => &x.attrs,
            Expr::Return(x) => &x.attrs,
            Expr::Struct(x) => &x.attrs,
            _ => &[],
        };
        if super::has_cfg_test(attrs) {
            return;
        }
        match expr {
            Expr::Macro(m) => {
                self.check_macro(&m.mac, false);
                return;
            }
            Expr::Path(ep) if self.is_response_tags_path(&ep.path) => {
                self.em
                    .emit(self.path, ln(ep.path.span()), MSG_T3_DESC_RESPONSE_TAGS);
            }
            Expr::Struct(st) => {
                let st_name = st
                    .path
                    .segments
                    .last()
                    .map(|s| s.ident.to_string())
                    .unwrap_or_default();
                let cap_field = st
                    .fields
                    .iter()
                    .find(|f| matches!(&f.member, Member::Named(id) if id == "capabilities"));
                if st_name == "ProviderDescriptor" || cap_field.is_some() {
                    self.saw_provider_descriptor = true;
                    if st.rest.is_some() {
                        self.em.emit(self.path, ln(st.span()), MSG_T3_DESC_DESK_MCP);
                    }
                    if let Some(cf) = cap_field {
                        if let Expr::Struct(cap_st) = unwrap_e(&cf.expr) {
                            if self.validate_caps_struct(cap_st) {
                                self.saw_valid_descriptor_caps = true;
                            }
                        } else {
                            self.em
                                .emit(self.path, ln(cf.expr.span()), MSG_T3_DESC_DESK_MCP);
                        }
                    } else {
                        self.em.emit(self.path, ln(st.span()), MSG_T3_DESC_DESK_MCP);
                    }
                } else if (matches!(
                    st_name.as_str(),
                    "Capabilities" | "ProviderCapabilities" | "Caps"
                ) || st.fields.iter().any(|f| {
                    matches!(&f.member, Member::Named(id) if matches!(id.to_string().as_str(), "bot_routing" | "text_only_one_shot"))
                })) && self.validate_caps_struct(st) {
                    self.saw_valid_standalone_caps = true;
                }
            }
            _ => {}
        }
        visit::visit_expr(self, expr);
    }
}

pub(crate) fn check_descriptor_file(path: &str, file: &File, em: &mut Emitter) {
    if path != PROVIDERS_AGY_PATH {
        return;
    }
    let mut w = DescWalker {
        path,
        em,
        bot_routing_idents: BTreeSet::from(["BotRouting".into()]),
        desk_mcp_idents: BTreeSet::new(),
        response_tags_idents: BTreeSet::new(),
        saw_provider_descriptor: false,
        saw_valid_descriptor_caps: false,
        saw_valid_standalone_caps: false,
    };
    w.visit_file(file);
    let ok = if w.saw_provider_descriptor {
        w.saw_valid_descriptor_caps
    } else {
        w.saw_valid_standalone_caps
    };
    if !ok {
        em.emit(path, 1, MSG_T3_DESC_DESK_MCP);
        em.emit(path, 1, MSG_T3_DESC_TEXT_ONLY);
    }
}
