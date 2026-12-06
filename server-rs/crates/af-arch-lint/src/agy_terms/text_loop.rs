use std::collections::BTreeMap;

use syn::parse::Parser;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprGroup, ExprIf, ExprLit, ExprMatch, ExprParen,
    ExprUnary, FieldValue, File, ImplItem, Item, Lit, Local, Macro, Member, Pat, PatParen, PatPath,
    PatReference, PatType, Path, Stmt, TraitItem, UnOp, UseTree, Visibility,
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
                if path_ends(&ep.path, &["SupportedProvider", "Claude"])
                    || path_ends(&ep.path, &["SupportedProvider", "Codex"])
                    || path_ends(&ep.path, &["SupportedProvider", "Agy"])
                    || path_ends(&ep.path, &["BotRouting", "ResponseTags"])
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
                if let Some((s, _)) = lit_str(&el.lit)
                    && matches!(s.as_str(), "agy" | "antigravity")
                {
                    self.mentions_agy = true;
                }
            }
            Expr::Macro(m) => {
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
                if ids.iter().any(|(id, _)| {
                    matches!(id.as_str(), "Claude" | "Codex" | "Agy" | "ResponseTags")
                }) {
                    self.has_disallowed_op_or_const = true;
                }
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
        && let Expr::Closure(cl) = unwrap_parens(&mc.args[0])
        && cl.inputs.len() == 1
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
                s.invalidate(&id);
            }
        }
    }

    fn is_guarded_non_mcp(&self) -> bool {
        self.guards.last() == Some(&GuardKind::NonMcpGuard)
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
        self.fn_scopes.push(FnScope::new());
        self.visit_block(b);
        self.fn_scopes.pop();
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
        if !scan_cond(u).has_disallowed_op_or_const
            && is_routing_eq_target(u, &["BotRouting", "ResponseTags"])
        {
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
                self.use_frames.push(BTreeMap::new());
                visit::visit_item_mod(self, m);
                self.use_frames.pop();
            }
            Item::Impl(im) if super::has_cfg_test(&im.attrs) => {}
            Item::Trait(tr) if super::has_cfg_test(&tr.attrs) => {}
            Item::Const(c) if super::has_cfg_test(&c.attrs) => {}
            Item::Static(s) if super::has_cfg_test(&s.attrs) => {}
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

    fn visit_arm(&mut self, arm: &'ast Arm) {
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
        let arm_guard = if pat_agy || guard_agy {
            Some(GuardKind::McpBranch)
        } else if arm.guard.is_none()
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
                let pushed = if let Some(fs) = self.fn_scopes.last_mut() {
                    fs.frames.push(BTreeMap::new());
                    true
                } else {
                    false
                };
                for input in &cl.inputs {
                    self.invalidate_pat(input);
                }
                self.visit_expr(&cl.body);
                if pushed && let Some(fs) = self.fn_scopes.last_mut() {
                    fs.frames.pop();
                }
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
                        fs.invalidate(&id);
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
                        fs.invalidate(&id);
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
                for arm in arms {
                    self.visit_arm(arm);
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
    saw_desk_mcp: bool,
    saw_text_only_false: bool,
    response_tags_alias: bool,
}

impl DescWalker<'_> {
    fn walk_use_tree(&mut self, tree: &UseTree) {
        match tree {
            UseTree::Path(p) => self.walk_use_tree(&p.tree),
            UseTree::Group(g) => g.items.iter().for_each(|i| self.walk_use_tree(i)),
            UseTree::Name(n) if n.ident == "ResponseTags" => {
                self.response_tags_alias = true;
                self.em
                    .emit(self.path, ln(n.ident.span()), MSG_T3_DESC_RESPONSE_TAGS);
            }
            UseTree::Rename(r) if r.ident == "ResponseTags" => {
                self.response_tags_alias = true;
                self.em
                    .emit(self.path, ln(r.ident.span()), MSG_T3_DESC_RESPONSE_TAGS);
            }
            _ => {}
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
            Item::Use(u) if !super::has_cfg_test(&u.attrs) => self.walk_use_tree(&u.tree),
            Item::Use(_) => {}
            Item::Macro(m) if super::has_cfg_test(&m.attrs) => {}
            _ => visit::visit_item(self, item),
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        match item {
            ImplItem::Const(c) if super::has_cfg_test(&c.attrs) => {}
            ImplItem::Fn(f) if super::has_cfg_test(&f.attrs) => {}
            ImplItem::Macro(m) if super::has_cfg_test(&m.attrs) => {}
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
            Stmt::Macro(m) if super::has_cfg_test(&m.attrs) => {}
            _ => visit::visit_stmt(self, stmt),
        }
    }

    fn visit_field_value(&mut self, fv: &'ast FieldValue) {
        if super::has_cfg_test(&fv.attrs) {
            return;
        }
        if let Member::Named(id) = &fv.member {
            if id == "bot_routing" {
                if expr_path_ends(&fv.expr, &["BotRouting", "DeskMcpTools"]) {
                    self.saw_desk_mcp = true;
                } else if expr_path_ends(&fv.expr, &["BotRouting", "ResponseTags"]) {
                    self.em
                        .emit(self.path, ln(fv.expr.span()), MSG_T3_DESC_RESPONSE_TAGS);
                } else {
                    self.em
                        .emit(self.path, ln(fv.expr.span()), MSG_T3_DESC_DESK_MCP);
                }
            } else if id == "text_only_one_shot" {
                if matches!(
                    unwrap_e(&fv.expr),
                    Expr::Lit(ExprLit {
                        lit: Lit::Bool(b),
                        ..
                    }) if !b.value
                ) {
                    self.saw_text_only_false = true;
                } else {
                    self.em
                        .emit(self.path, ln(fv.expr.span()), MSG_T3_DESC_TEXT_ONLY);
                }
            }
        }
        visit::visit_field_value(self, fv);
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        if let Pat::Path(pp) = pat
            && (path_ends(&pp.path, &["BotRouting", "ResponseTags"])
                || (self.response_tags_alias && pp.path.is_ident("ResponseTags")))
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
        if let Expr::Path(ep) = expr
            && (path_ends(&ep.path, &["BotRouting", "ResponseTags"])
                || (self.response_tags_alias && ep.path.is_ident("ResponseTags")))
        {
            self.em
                .emit(self.path, ln(ep.path.span()), MSG_T3_DESC_RESPONSE_TAGS);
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
        saw_desk_mcp: false,
        saw_text_only_false: false,
        response_tags_alias: false,
    };
    w.visit_file(file);
    let (saw_desk_mcp, saw_text_only_false) = (w.saw_desk_mcp, w.saw_text_only_false);
    if !saw_desk_mcp {
        em.emit(path, 1, MSG_T3_DESC_DESK_MCP);
    }
    if !saw_text_only_false {
        em.emit(path, 1, MSG_T3_DESC_TEXT_ONLY);
    }
}
