use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::Comma;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprIf, ExprMatch, ExprMethodCall, Item, Lit, Pat, Stmt};

use super::rust_extract::{
    collect_rust_consts, extract_pat_ident, extract_rust_block_calls, has_test_or_cfg_test_attr,
};
use super::web_extract::{
    Delims, WebTok, WebTokKind, call_open_after_callee, extract_web_calls, find_fn_body_brace,
    find_top_level_stop, find_top_level_ternary, is_member_dot, is_prop_access, matching_delim,
    parse_arrow_fn, skip_type_ann, split_top_level, strip_outer_parens_and_ts, tok_ident,
    tok_punct, tokenize_web_source,
};
use super::{ClientHttpCall, collect_repo_sources, is_skipped_rust_path, is_skipped_web_path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnavailableUiBehavior {
    Hidden,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EntryPointCall {
    pub client: String,
    pub source_file: String,
    pub entry_symbol: String,
    pub method: String,
    pub path: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CapabilityGuardBinding {
    pub client: String,
    pub source_file: String,
    pub entry_symbol: String,
    pub method: String,
    pub path: String,
    pub cap_id: String,
    pub ui_behavior: UnavailableUiBehavior,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GuardViolationReason {
    MissingGuard,
    MissingUnavailableUiBehavior,
    NoEntryPointsFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryPointGuardReport {
    pub entry: EntryPointCall,
    pub cap_id: String,
    pub guarded: bool,
    pub ui_behavior: Option<UnavailableUiBehavior>,
    pub violation: Option<GuardViolationReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityGuardAudit {
    pub client: String,
    pub method: String,
    pub path: String,
    pub cap_id: String,
    pub entry_reports: Vec<EntryPointGuardReport>,
    pub missing_reason: Option<GuardViolationReason>,
}

impl CapabilityGuardAudit {
    pub fn is_guarded(&self) -> bool {
        self.missing_reason.is_none()
            && !self.entry_reports.is_empty()
            && self.entry_reports.iter().all(|r| r.guarded)
    }

    pub fn guard_bindings(&self) -> Vec<CapabilityGuardBinding> {
        let mut out = Vec::new();
        for r in &self.entry_reports {
            if r.guarded
                && let Some(ui_behavior) = r.ui_behavior
            {
                let e = &r.entry;
                out.push(CapabilityGuardBinding {
                    client: e.client.clone(),
                    source_file: e.source_file.clone(),
                    entry_symbol: e.entry_symbol.clone(),
                    method: e.method.clone(),
                    path: e.path.clone(),
                    cap_id: r.cap_id.clone(),
                    ui_behavior,
                    line: e.line,
                });
            }
        }
        out
    }
}

pub fn capability_enum_variant(cap_id: &str) -> String {
    let mut out = String::new();
    for p in cap_id.split(['.', '_']).filter(|p| !p.is_empty()) {
        let mut c = p.chars();
        if let Some(f) = c.next() {
            out.push(f.to_ascii_uppercase());
            out.push_str(c.as_str());
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CapRef {
    Variant(String),
    Wire(String),
}

impl CapRef {
    fn matches(&self, cap_id: &str) -> bool {
        match self {
            Self::Wire(w) => w == cap_id,
            Self::Variant(v) => v == &capability_enum_variant(cap_id),
        }
    }
}

#[derive(Debug, Clone)]
enum CapVal {
    Bool(CapRef, bool),
    State(CapRef),
}

impl CapVal {
    fn comb(or: bool, l: Option<Self>, r: Option<Self>) -> Option<Self> {
        match (l, r) {
            (Some(Self::Bool(c, b)), _) | (_, Some(Self::Bool(c, b))) if b != or => {
                Some(Self::Bool(c, b))
            }
            (Some(Self::Bool(a, ba)), Some(Self::Bool(b, bb))) if a == b && ba == bb => {
                Some(Self::Bool(a, ba))
            }
            _ => None,
        }
    }

    fn claims(
        val: Option<Self>,
        behavior: Option<UnavailableUiBehavior>,
    ) -> (Option<GuardClaim>, Option<GuardClaim>) {
        match val {
            Some(Self::Bool(cap, true)) => (Some(GuardClaim { cap, behavior }), None),
            Some(Self::Bool(cap, false)) => (None, Some(GuardClaim { cap, behavior })),
            _ => (None, None),
        }
    }
}

fn disabled_claim(name: &str, val: Option<CapVal>) -> Option<GuardClaim> {
    let cap = match (name, val) {
        ("disabled" | "aria-disabled", Some(CapVal::Bool(c, false)))
        | ("enabled", Some(CapVal::Bool(c, true))) => c,
        _ => return None,
    };
    Some(GuardClaim {
        cap,
        behavior: Some(UnavailableUiBehavior::Disabled),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GuardClaim {
    cap: CapRef,
    behavior: Option<UnavailableUiBehavior>,
}

#[derive(Debug, Clone)]
struct CallSite {
    line: usize,
    target: CallTarget,
    guards: Vec<GuardClaim>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CallTarget {
    Http { method: String, path: String },
    Fn { file: String, sym: String },
}

type FnKey = (String, String);
type Edge<'a> = (&'a str, &'a str, &'a CallSite);

#[derive(Debug, Clone, Default)]
pub struct ClientGuardInventory {
    rust_fns: BTreeMap<FnKey, Vec<CallSite>>,
    web_fns: BTreeMap<FnKey, Vec<CallSite>>,
}

pub fn collect_repo_guard_inventory(repo_root: &Path) -> Result<ClientGuardInventory, String> {
    let rs = [
        "experiments/desk-gpui/crates/desk-protocol/src",
        "experiments/desk-gpui/crates/desk-gpui/src",
    ];
    let mut files = collect_repo_sources(repo_root, &rs, &["rs"], is_skipped_rust_path)?;
    files.extend(collect_repo_sources(
        repo_root,
        &["app/apps/web/src"],
        &["ts", "tsx"],
        is_skipped_web_path,
    )?);
    ClientGuardInventory::from_sources(&files)
}

pub fn analyze_sources_guard_inventory(
    files: &BTreeMap<String, String>,
) -> Result<ClientGuardInventory, String> {
    ClientGuardInventory::from_sources(files)
}

pub fn verify_unavailable_ui_guards(
    files: &BTreeMap<String, String>,
    client: &str,
    method: &str,
    path: &str,
    cap_id: &str,
) -> Result<CapabilityGuardAudit, String> {
    ClientGuardInventory::from_sources(files)?.verify_guarded(client, method, path, cap_id)
}

fn walk<'a>(
    callers: &BTreeMap<(&'a str, &'a str), Vec<Edge<'a>>>,
    req: (&str, &str, &str),
    node: (&'a str, &'a str, usize),
    acc: Vec<GuardClaim>,
    visited: &mut BTreeSet<(&'a str, &'a str)>,
    out: &mut Vec<(EntryPointCall, Vec<GuardClaim>)>,
) {
    let (file, sym, line) = node;
    if visited.len() > 16 || !visited.insert((file, sym)) {
        return;
    }
    let key = if req.0 == "gpui" {
        ("", sym)
    } else {
        (file, sym)
    };
    let mut edges = callers.get(&key).cloned().unwrap_or_default();
    if req.0 == "gpui"
        && let Some((_, s)) = sym.rsplit_once("::")
        && let Some(ex) = callers.get(&("", s))
    {
        edges.extend(ex.iter().copied());
    }
    let mut stepped = false;
    for (cf, cs, site) in edges {
        if !visited.contains(&(cf, cs)) {
            stepped = true;
            let mut next = acc.clone();
            next.extend(site.guards.iter().cloned());
            walk(callers, req, (cf, cs, site.line), next, visited, out);
        }
    }
    if !stepped {
        let ep = EntryPointCall {
            client: req.0.into(),
            source_file: file.into(),
            entry_symbol: sym.into(),
            method: req.1.into(),
            path: req.2.into(),
            line,
        };
        out.push((ep, acc));
    }
    visited.remove(&(file, sym));
}

impl ClientGuardInventory {
    pub fn from_sources(files: &BTreeMap<String, String>) -> Result<Self, String> {
        let mut inv = Self::default();
        let all: BTreeSet<String> = files.keys().cloned().collect();
        for (rel, src) in files {
            if rel.ends_with(".rs") && !is_skipped_rust_path(rel) {
                analyze_rust_file(src, rel, &mut inv)?;
            } else if [".ts", ".tsx", ".js", ".jsx"]
                .iter()
                .any(|e| rel.ends_with(e))
                && !is_skipped_web_path(rel)
            {
                analyze_web_file(src, rel, &all, &mut inv)?;
            }
        }
        Ok(inv)
    }

    pub fn entry_points_for(&self, client: &str, method: &str, path: &str) -> Vec<EntryPointCall> {
        self.resolve_paths(client, method, path)
            .into_iter()
            .map(|(e, _)| e)
            .collect()
    }

    pub fn guard_bindings_for(
        &self,
        client: &str,
        method: &str,
        path: &str,
        cap_id: &str,
    ) -> Vec<CapabilityGuardBinding> {
        self.audit_endpoint(client, method, path, cap_id)
            .guard_bindings()
    }

    pub fn audit_endpoint(
        &self,
        client: &str,
        method: &str,
        path: &str,
        cap_id: &str,
    ) -> CapabilityGuardAudit {
        let mut by_ep: BTreeMap<(String, String, usize), (EntryPointCall, Vec<GuardClaim>)> =
            BTreeMap::new();
        for (e, claims) in self.resolve_paths(client, method, path) {
            let k = (e.source_file.clone(), e.entry_symbol.clone(), e.line);
            by_ep.entry(k).or_insert((e, Vec::new())).1.extend(claims);
        }
        let missing_reason = by_ep
            .is_empty()
            .then_some(GuardViolationReason::NoEntryPointsFound);
        let mut entry_reports = Vec::new();
        for (entry, claims) in by_ep.into_values() {
            let (mut matched, mut ui_behavior) = (false, None);
            for c in claims.iter().filter(|c| c.cap.matches(cap_id)) {
                matched = true;
                ui_behavior = ui_behavior.or(c.behavior);
            }
            let violation = match (ui_behavior.is_some(), matched) {
                (true, _) => None,
                (false, false) => Some(GuardViolationReason::MissingGuard),
                (false, true) => Some(GuardViolationReason::MissingUnavailableUiBehavior),
            };
            entry_reports.push(EntryPointGuardReport {
                entry,
                cap_id: cap_id.into(),
                guarded: ui_behavior.is_some(),
                ui_behavior,
                violation,
            });
        }
        CapabilityGuardAudit {
            client: client.into(),
            method: method.into(),
            path: path.into(),
            cap_id: cap_id.into(),
            entry_reports,
            missing_reason,
        }
    }

    pub fn verify_guarded(
        &self,
        client: &str,
        method: &str,
        path: &str,
        cap_id: &str,
    ) -> Result<CapabilityGuardAudit, String> {
        let audit = self.audit_endpoint(client, method, path, cap_id);
        if audit.is_guarded() {
            return Ok(audit);
        }
        if let Some(r) = audit.missing_reason {
            return Err(format!(
                "unguarded capability {cap_id} for {client} {method} {path}: {r:?}"
            ));
        }
        let mut parts = Vec::new();
        for r in audit.entry_reports.iter().filter(|r| !r.guarded) {
            let v = r.violation.unwrap_or(GuardViolationReason::MissingGuard);
            parts.push(format!(
                "{}:{}#{} ({v:?})",
                r.entry.source_file, r.entry.line, r.entry.entry_symbol
            ));
        }
        Err(format!(
            "unguarded capability {cap_id} for {client} {method} {path}: {}",
            parts.join(", ")
        ))
    }

    pub fn check_all(&self, requirements: &[(&str, &str, &str, &str)]) -> Result<(), String> {
        let errs: Vec<_> = requirements
            .iter()
            .filter_map(|&(c, m, p, cap)| self.verify_guarded(c, m, p, cap).err())
            .collect();
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs.join("\n"))
        }
    }

    fn resolve_paths(
        &self,
        client: &str,
        method: &str,
        path: &str,
    ) -> Vec<(EntryPointCall, Vec<GuardClaim>)> {
        let Some(src_fns) = (match client {
            "gpui" => Some(&self.rust_fns),
            "web" => Some(&self.web_fns),
            _ => None,
        }) else {
            return Vec::new();
        };
        let (mut callers, mut roots) = (BTreeMap::<(&str, &str), Vec<Edge>>::new(), Vec::new());
        for ((f, sym), sites) in src_fns {
            for site in sites {
                match &site.target {
                    CallTarget::Http { method: m, path: p } if m == method && p == path => {
                        roots.push((f.as_str(), sym.as_str(), site))
                    }
                    CallTarget::Fn { file, sym: cs } => {
                        callers.entry((file, cs)).or_default().push((f, sym, site));
                        if file.is_empty()
                            && let Some((_, s)) = cs.rsplit_once("::")
                        {
                            callers.entry(("", s)).or_default().push((f, sym, site));
                        }
                    }
                    CallTarget::Http { .. } => {}
                }
            }
        }
        let (mut visited, mut out) = (BTreeSet::new(), Vec::new());
        for (f, sym, site) in roots {
            walk(
                &callers,
                (client, method, path),
                (f, sym, site.line),
                site.guards.clone(),
                &mut visited,
                &mut out,
            );
        }
        out
    }
}

#[derive(Default)]
struct Tracker {
    http: BTreeMap<usize, Vec<ClientHttpCall>>,
    active: Vec<GuardClaim>,
    in_handler: bool,
    sites: Vec<CallSite>,
}

impl Tracker {
    fn new(calls: Vec<ClientHttpCall>, in_handler: bool) -> Self {
        let mut http: BTreeMap<usize, Vec<ClientHttpCall>> = BTreeMap::new();
        for c in calls {
            http.entry(c.line).or_default().push(c);
        }
        Self {
            http,
            in_handler,
            ..Default::default()
        }
    }

    fn hide(&self) -> Option<UnavailableUiBehavior> {
        (!self.in_handler).then_some(UnavailableUiBehavior::Hidden)
    }

    fn push(&mut self, claim: Option<GuardClaim>) -> usize {
        let s = self.active.len();
        self.active.extend(claim);
        s
    }

    fn emit(&mut self, line: usize, target: CallTarget) {
        self.sites.push(CallSite {
            line,
            target,
            guards: self.active.clone(),
        });
    }

    fn emit_http(&mut self, c: ClientHttpCall) {
        self.emit(
            c.line,
            CallTarget::Http {
                method: c.method,
                path: c.path,
            },
        );
    }

    fn take_http(&mut self, line: usize) {
        for c in self.http.remove(&line).unwrap_or_default() {
            self.emit_http(c);
        }
    }

    fn finish(&mut self) -> Vec<CallSite> {
        self.active.clear();
        for c in std::mem::take(&mut self.http).into_values().flatten() {
            self.emit_http(c);
        }
        std::mem::take(&mut self.sites)
    }
}

fn analyze_rust_file(
    src: &str,
    source_file: &str,
    inv: &mut ClientGuardInventory,
) -> Result<(), String> {
    let file = syn::parse_file(src).map_err(|e| format!("parse {source_file}: {e}"))?;
    let consts = collect_rust_consts(&file.items);
    RsFileV {
        file: source_file.into(),
        consts,
        prefix: Vec::new(),
        inv,
    }
    .visit_file(&file);
    Ok(())
}

struct RsFileV<'a> {
    file: String,
    consts: BTreeMap<String, Vec<String>>,
    prefix: Vec<String>,
    inv: &'a mut ClientGuardInventory,
}

impl RsFileV<'_> {
    fn scan_fn(&mut self, name: &str, block: &syn::Block) {
        let sym = if self.prefix.is_empty() {
            name.into()
        } else {
            format!("{}::{name}", self.prefix.join("::"))
        };
        let tail = sym.rsplit("::").next().unwrap_or(&sym);
        let calls = extract_rust_block_calls(&self.file, &self.consts, block);
        let mut v = RsFnV {
            tr: Tracker::new(
                calls,
                tail.starts_with("on_") || tail.starts_with("handle_"),
            ),
            scopes: vec![BTreeMap::new()],
        };
        v.visit_block(block);
        let sites = v.tr.finish();
        self.inv
            .rust_fns
            .entry((self.file.clone(), sym))
            .or_default()
            .extend(sites);
    }
}

impl<'ast> Visit<'ast> for RsFileV<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(m) if !has_test_or_cfg_test_attr(&m.attrs) => {
                self.prefix.push(m.ident.to_string());
                visit::visit_item_mod(self, m);
                self.prefix.pop();
            }
            Item::Fn(f) if !has_test_or_cfg_test_attr(&f.attrs) => {
                self.scan_fn(&f.sig.ident.to_string(), &f.block)
            }
            Item::Impl(imp) if !has_test_or_cfg_test_attr(&imp.attrs) => {
                let ty = match imp.self_ty.as_ref() {
                    syn::Type::Path(tp) => last_ident(&tp.path).unwrap_or_else(|| "Impl".into()),
                    _ => "Impl".into(),
                };
                for item in &imp.items {
                    if let syn::ImplItem::Fn(m) = item
                        && !has_test_or_cfg_test_attr(&m.attrs)
                    {
                        self.scan_fn(&format!("{ty}::{}", m.sig.ident), &m.block);
                    }
                }
            }
            Item::Mod(_) | Item::Fn(_) | Item::Impl(_) => {}
            _ => visit::visit_item(self, item),
        }
    }
}

struct RsFnV {
    tr: Tracker,
    scopes: Vec<BTreeMap<String, CapVal>>,
}

impl RsFnV {
    fn eval_cap(&self, expr: &Expr) -> Option<CapVal> {
        match unwrap_expr(expr) {
            Expr::Path(ep) => {
                let id = ep.path.get_ident()?.to_string();
                self.scopes.iter().rev().find_map(|s| s.get(&id).cloned())
            }
            Expr::Unary(eu) if matches!(eu.op, syn::UnOp::Not(_)) => {
                match self.eval_cap(&eu.expr)? {
                    CapVal::Bool(c, b) => Some(CapVal::Bool(c, !b)),
                    CapVal::State(_) => None,
                }
            }
            Expr::Binary(eb) => match eb.op {
                syn::BinOp::And(_) => {
                    CapVal::comb(false, self.eval_cap(&eb.left), self.eval_cap(&eb.right))
                }
                syn::BinOp::Or(_) => {
                    CapVal::comb(true, self.eval_cap(&eb.left), self.eval_cap(&eb.right))
                }
                syn::BinOp::Eq(_) | syn::BinOp::Ne(_) => {
                    let eq = matches!(eb.op, syn::BinOp::Eq(_));
                    for (a, b) in [(&*eb.left, &*eb.right), (&*eb.right, &*eb.left)] {
                        if let (Some(CapVal::State(c)), Expr::Path(ep)) =
                            (self.eval_cap(a), unwrap_expr(b))
                            && let Some(s) = last_ident(&ep.path)
                            && matches!(s.as_str(), "Available" | "Unavailable")
                        {
                            return Some(CapVal::Bool(c, (s == "Available") == eq));
                        }
                    }
                    None
                }
                _ => None,
            },
            Expr::MethodCall(mc) => {
                let m = mc.method.to_string();
                if let Some(v) = cap_fn(&m, &mc.args) {
                    return Some(v);
                }
                if m == "get"
                    && let Some(c) = mc.args.first().and_then(extract_cap_ref)
                {
                    let has_caps = matches!(unwrap_expr(&mc.receiver), Expr::Field(ef) if matches!(&ef.member, syn::Member::Named(i) if i == "capabilities"))
                        || matches!(unwrap_expr(&mc.receiver), Expr::Path(ep) if ep.path.segments.iter().any(|s| s.ident == "capabilities"));
                    if has_caps || matches!(c, CapRef::Variant(_)) {
                        return Some(CapVal::State(c));
                    }
                }
                (m == "is_available")
                    .then(|| match self.eval_cap(&mc.receiver) {
                        Some(CapVal::State(c)) => Some(CapVal::Bool(c, true)),
                        _ => None,
                    })
                    .flatten()
            }
            Expr::Call(ec) => match ec.func.as_ref() {
                Expr::Path(ep) => cap_fn(&last_ident(&ep.path)?, &ec.args),
                _ => None,
            },
            _ => None,
        }
    }

    fn disabled_guards(&self, mut expr: &Expr) -> Vec<GuardClaim> {
        let mut guards = Vec::new();
        while let Expr::MethodCall(mc) = expr {
            if let Some(a) = mc.args.first()
                && let Some(c) = disabled_claim(&mc.method.to_string(), self.eval_cap(a))
            {
                guards.push(c);
            }
            expr = &mc.receiver;
        }
        guards
    }

    fn emit_rust(&mut self, line: usize, sym: String) {
        if !is_ignored_rust(sym.rsplit("::").next().unwrap_or(&sym)) {
            self.tr.emit(
                line,
                CallTarget::Fn {
                    file: String::new(),
                    sym,
                },
            );
        }
    }
}

impl<'ast> Visit<'ast> for RsFnV {
    fn visit_item(&mut self, item: &'ast Item) {
        if !matches!(item, Item::Fn(f) if has_test_or_cfg_test_attr(&f.attrs)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.scopes.push(BTreeMap::new());
        let saved = self.tr.active.len();
        for stmt in &block.stmts {
            if let Stmt::Expr(Expr::If(e_if), _) = stmt
                && e_if.else_branch.is_none()
                && e_if.then_branch.stmts.iter().any(|s| {
                    matches!(
                        s,
                        Stmt::Expr(Expr::Return(_) | Expr::Break(_) | Expr::Continue(_), _)
                    )
                })
                && let Some(CapVal::Bool(cap, false)) = self.eval_cap(&e_if.cond)
            {
                self.tr.active.push(GuardClaim {
                    cap,
                    behavior: self.tr.hide(),
                });
                self.visit_expr(&e_if.cond);
                continue;
            }
            if let Stmt::Local(loc) = stmt
                && let (Some(init), Some(id)) = (&loc.init, extract_pat_ident(&loc.pat))
                && let Some(v) = self.eval_cap(&init.expr)
                && let Some(top) = self.scopes.last_mut()
            {
                top.insert(id, v);
            }
            self.visit_stmt(stmt);
        }
        self.tr.active.truncate(saved);
        self.scopes.pop();
    }

    fn visit_expr_if(&mut self, e_if: &'ast ExprIf) {
        self.visit_expr(&e_if.cond);
        let (tc, ec) = CapVal::claims(self.eval_cap(&e_if.cond), self.tr.hide());
        let s = self.tr.push(tc);
        self.visit_block(&e_if.then_branch);
        self.tr.active.truncate(s);
        if let Some((_, br)) = &e_if.else_branch {
            let s = self.tr.push(ec);
            self.visit_expr(br);
            self.tr.active.truncate(s);
        }
    }

    fn visit_expr_match(&mut self, e_match: &'ast ExprMatch) {
        self.visit_expr(&e_match.expr);
        let (hide, scr) = (self.tr.hide(), self.eval_cap(&e_match.expr));
        for arm in &e_match.arms {
            let cap = match &scr {
                Some(CapVal::State(c))
                    if matches!(&arm.pat, Pat::Path(p) if last_ident(&p.path).as_deref() == Some("Available"))
                        || matches!(&arm.pat, Pat::Ident(pi) if pi.ident == "Available") =>
                {
                    Some(c.clone())
                }
                Some(CapVal::Bool(c, true)) if matches!(&arm.pat, Pat::Lit(pl) if matches!(&pl.lit, Lit::Bool(b) if b.value)) => {
                    Some(c.clone())
                }
                _ => None,
            };
            let s = self.tr.push(cap.map(|cap| GuardClaim {
                cap,
                behavior: hide,
            }));
            self.visit_expr(&arm.body);
            self.tr.active.truncate(s);
        }
    }

    fn visit_expr_method_call(&mut self, mc: &'ast ExprMethodCall) {
        let line = mc.span().start().line;
        self.tr.take_http(line);
        let m = mc.method.to_string();
        if m == "when" && mc.args.len() >= 2 {
            self.visit_expr(&mc.receiver);
            self.visit_expr(&mc.args[0]);
            let (tc, _) = CapVal::claims(self.eval_cap(&mc.args[0]), self.tr.hide());
            let s = self.tr.push(tc);
            self.visit_expr(&mc.args[1]);
            self.tr.active.truncate(s);
            return;
        }
        if m == "listener"
            && let Some(Expr::Path(ep)) = mc.args.first()
            && let Some(id) = last_ident(&ep.path)
        {
            self.emit_rust(line, id);
        }
        let is_hook = matches!(m.as_str(), "on_click" | "on_mouse_down" | "on_action");
        let chain_d = if is_hook {
            self.disabled_guards(&mc.receiver)
        } else {
            Vec::new()
        };
        self.emit_rust(line, m);
        self.visit_expr(&mc.receiver);
        let (prev, saved) = (self.tr.in_handler, self.tr.active.len());
        if is_hook {
            self.tr.in_handler = true;
            self.tr.active.extend(chain_d);
        }
        for arg in &mc.args {
            self.visit_expr(arg);
        }
        self.tr.active.truncate(saved);
        self.tr.in_handler = prev;
    }

    fn visit_expr_call(&mut self, ec: &'ast ExprCall) {
        let line = ec.span().start().line;
        self.tr.take_http(line);
        if let Expr::Path(ep) = ec.func.as_ref() {
            let segs: Vec<_> = ep
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            self.emit_rust(line, segs.join("::"));
        }
        visit::visit_expr_call(self, ec);
    }
}

fn last_ident(p: &syn::Path) -> Option<String> {
    p.segments.last().map(|s| s.ident.to_string())
}

fn unwrap_expr(mut e: &Expr) -> &Expr {
    loop {
        match e {
            Expr::Paren(p) => e = &p.expr,
            Expr::Reference(r) => e = &r.expr,
            Expr::Try(t) => e = &t.expr,
            _ => return e,
        }
    }
}

fn cap_fn(name: &str, args: &Punctuated<Expr, Comma>) -> Option<CapVal> {
    let cap = args.iter().find_map(extract_cap_ref)?;
    match name {
        "is_capability_available" | "has_capability" | "capability_available" => {
            Some(CapVal::Bool(cap, true))
        }
        "capability_state" | "get_capability" => Some(CapVal::State(cap)),
        _ => None,
    }
}

fn extract_cap_ref(expr: &Expr) -> Option<CapRef> {
    match unwrap_expr(expr) {
        Expr::Path(ep)
            if ep.path.segments.len() >= 2
                && ep.path.segments.iter().any(|s| s.ident == "CapabilityId") =>
        {
            last_ident(&ep.path).map(CapRef::Variant)
        }
        Expr::Lit(el) => match &el.lit {
            Lit::Str(ls) => Some(CapRef::Wire(ls.value())),
            _ => None,
        },
        _ => None,
    }
}

fn is_ignored_rust(name: &str) -> bool {
    "new|clone|copied|into|from|ok|err|unwrap_or|map|and_then|filter|collect|len|is_empty|iter|push|extend|child|children|when|when_some|on_click|on_mouse_down|on_action|disabled|enabled|listener|arc|Arc|Some|None|Ok|Err"
        .split('|')
        .any(|s| s == name)
}

fn analyze_web_file(
    src: &str,
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    inv: &mut ClientGuardInventory,
) -> Result<(), String> {
    let (lex, toks) = tokenize_web_source(src, rel_path);
    let imports = parse_ts_imports(&toks, rel_path, all_paths);
    let mut tr = Tracker::new(extract_web_calls(src, rel_path)?, false);
    let mut i = 0usize;
    while i < toks.len() {
        let Some((fn_name, b_start, b_close, next_i)) = parse_top_web_fn(&toks, i) else {
            i += 1;
            continue;
        };
        let body = &toks[b_start..b_close];
        let is_component = body
            .windows(2)
            .any(|w| w[0].is_punct(b'<') && w[1].ident().is_some_and(is_jsx_tag));
        tr.sites.clear();
        tr.active.clear();
        tr.in_handler = false;
        let mut ctx = WebCtx {
            tr: &mut tr,
            fns: &mut inv.web_fns,
            file: rel_path.into(),
            owner: fn_name,
            lex: &lex,
            imports: &imports,
            scopes: vec![BTreeMap::new()],
            local_handlers: BTreeSet::new(),
            is_component,
        };
        ctx.scan_block(body, true);
        let sites = std::mem::take(&mut ctx.tr.sites);
        ctx.fns
            .entry((ctx.file, ctx.owner))
            .or_default()
            .extend(sites);
        i = next_i;
    }
    let mod_sites = tr.finish();
    if !mod_sites.is_empty() {
        inv.web_fns
            .entry((rel_path.into(), "<module>".into()))
            .or_default()
            .extend(mod_sites);
    }
    Ok(())
}

fn is_jsx_tag(tag: &str) -> bool {
    tag.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        || matches!(tag, "button" | "form" | "a" | "input" | "div" | "span")
}

fn parse_ts_imports(
    toks: &[WebTok],
    rel_path: &str,
    all_paths: &BTreeSet<String>,
) -> BTreeMap<String, FnKey> {
    let (mut map, mut i) = (BTreeMap::new(), 0usize);
    while i < toks.len() {
        if tok_ident(toks, i) != Some("import") {
            i += 1;
            continue;
        }
        let end = find_top_level_stop(toks, i + 1, b";", false);
        let s = &toks[i..end];
        i = end + 1;
        if let Some(fp) = s.iter().position(|t| t.is_ident("from"))
            && let Some(WebTokKind::Str(spec)) = s.get(fp + 1).map(|t| &t.kind)
            && let Some(res) = resolve_ts_import(rel_path, spec, all_paths)
            && let Some(ob) = s.iter().position(|t| t.is_punct(b'{'))
            && let Some(cb) = matching_delim(s, ob, b'{', b'}')
        {
            for item in split_top_level(&s[ob + 1..cb], b',', false) {
                let item = if tok_ident(item, 0) == Some("type") {
                    &item[1..]
                } else {
                    item
                };
                if let Some(orig) = tok_ident(item, 0) {
                    let loc = if tok_ident(item, 1) == Some("as") {
                        tok_ident(item, 2).unwrap_or(orig)
                    } else {
                        orig
                    };
                    map.insert(loc.into(), (res.clone(), orig.into()));
                }
            }
        }
    }
    map
}

fn resolve_ts_import(from_file: &str, spec: &str, all_paths: &BTreeSet<String>) -> Option<String> {
    if !spec.starts_with('.') {
        return None;
    }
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
    let b = parts.join("/");
    ["", ".ts", ".tsx", "/index.ts", "/index.tsx"]
        .into_iter()
        .map(|ext| format!("{b}{ext}"))
        .find(|c| all_paths.contains(c))
}

fn parse_top_web_fn(toks: &[WebTok], mut k: usize) -> Option<(String, usize, usize, usize)> {
    if tok_ident(toks, k) == Some("export") {
        k += 1 + usize::from(tok_ident(toks, k + 1) == Some("default"));
    }
    k += usize::from(tok_ident(toks, k) == Some("async"));
    if tok_ident(toks, k) == Some("function") {
        let name = tok_ident(toks, k + 1)?;
        let ob = find_fn_body_brace(toks, k + 2)?;
        let cb = matching_delim(toks, ob, b'{', b'}')?;
        return Some((name.into(), ob + 1, cb, cb + 1));
    }
    if matches!(tok_ident(toks, k), Some("const" | "let")) {
        let name = tok_ident(toks, k + 1)?;
        let eq = skip_type_ann(toks, k + 2);
        if tok_punct(toks, eq, b'=') {
            let semi = find_top_level_stop(toks, eq + 1, b";", false);
            if let Some((_, body, true)) = parse_arrow_fn(&toks[eq + 1..semi]) {
                let off = eq
                    + 1
                    + (body.as_ptr() as usize - toks[eq + 1..].as_ptr() as usize)
                        / std::mem::size_of::<WebTok>();
                return Some((name.into(), off, off + body.len(), semi + 1));
            }
        }
    }
    None
}

struct WebCtx<'a> {
    tr: &'a mut Tracker,
    fns: &'a mut BTreeMap<FnKey, Vec<CallSite>>,
    file: String,
    owner: String,
    lex: &'a crate::lexer::LexedFile,
    imports: &'a BTreeMap<String, FnKey>,
    scopes: Vec<BTreeMap<String, CapVal>>,
    local_handlers: BTreeSet<String>,
    is_component: bool,
}

impl WebCtx<'_> {
    fn hide(&self) -> Option<UnavailableUiBehavior> {
        (!self.tr.in_handler && self.is_component).then_some(UnavailableUiBehavior::Hidden)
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
        self.tr.emit(line, CallTarget::Fn { file, sym });
    }

    fn scan_claimed(&mut self, claim: Option<GuardClaim>, toks: &[WebTok]) {
        let s = self.tr.push(claim);
        self.scan_block(toks, false);
        self.tr.active.truncate(s);
    }

    fn eval_cap(&self, expr: &[WebTok]) -> Option<CapVal> {
        let toks = strip_outer_parens_and_ts(expr);
        if toks.is_empty() {
            return None;
        }
        if toks.len() == 1
            && let Some(id) = tok_ident(toks, 0)
        {
            return self.scopes.iter().rev().find_map(|s| s.get(id).cloned());
        }
        if tok_punct(toks, 0, b'!') {
            return match self.eval_cap(&toks[1..])? {
                CapVal::Bool(c, b) => Some(CapVal::Bool(c, !b)),
                CapVal::State(_) => None,
            };
        }
        if let Some(cap) = match_ts_cap_lookup(toks) {
            return Some(CapVal::State(cap));
        }
        for (is_or, ch) in [(true, b'|'), (false, b'&')] {
            if let Some((lhs, rhs, _)) = split_binop(toks, ch, ch, false) {
                return CapVal::comb(is_or, self.eval_cap(lhs), self.eval_cap(rhs));
            }
        }
        if let Some((lhs, rhs, eq)) = split_binop(toks, b'=', b'!', true) {
            let (e, l) = if str_lit(lhs).is_some() {
                (rhs, lhs)
            } else {
                (lhs, rhs)
            };
            let es = strip_outer_parens_and_ts(e);
            if es.len() >= 2
                && tok_ident(es, es.len() - 1) == Some("state")
                && is_member_dot(es, es.len() - 2)
                && let Some(CapVal::State(cap)) = self.eval_cap(&es[..es.len() - 2])
                && let Some(lit) = str_lit(l)
                && matches!(lit.as_str(), "available" | "unavailable")
            {
                return Some(CapVal::Bool(cap, (lit == "available") == eq));
            }
        }
        None
    }

    fn scan_block(&mut self, toks: &[WebTok], is_root: bool) {
        if !is_root {
            self.scopes.push(BTreeMap::new());
        }
        let saved = self.tr.active.len();
        let mut i = 0usize;
        while i < toks.len() {
            if matches!(tok_ident(toks, i), Some("const" | "let" | "var"))
                && let Some(n) = self.try_var_decl(toks, i)
            {
                i = n;
            } else if tok_ident(toks, i) == Some("function")
                && !self.tr.in_handler
                && let Some(name) = tok_ident(toks, i + 1)
                && let Some(ob) = find_fn_body_brace(toks, i + 2)
                && let Some(cb) = matching_delim(toks, ob, b'{', b'}')
            {
                self.scan_local(name, &toks[ob + 1..cb]);
                i = cb + 1;
            } else if tok_ident(toks, i) == Some("if")
                && tok_punct(toks, i + 1, b'(')
                && let Some(cc) = matching_delim(toks, i + 1, b'(', b')')
            {
                i = self.scan_if(toks, i + 2, cc);
            } else if tok_punct(toks, i, b'<')
                && let Some(n) = self.try_jsx(toks, i)
            {
                i = n;
            } else if tok_punct(toks, i, b'{')
                && let Some(close) = matching_delim(toks, i, b'{', b'}')
            {
                if !self.try_cond_expr(&toks[i + 1..close]) {
                    self.scan_block(&toks[i + 1..close], false);
                }
                i = close + 1;
            } else if let Some(name) = tok_ident(toks, i)
                && !is_prop_access(toks, i)
                && let Some(open) = call_open_after_callee(toks, i)
                && let Some(close) = matching_delim(toks, open, b'(', b')')
            {
                let line = self.lex.line_of_offset(toks[i].offset);
                self.tr.take_http(line);
                self.emit_web(line, name);
                self.scan_block(&toks[open + 1..close], true);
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
        let prev_sites = std::mem::take(&mut self.tr.sites);
        let prev_h = std::mem::replace(&mut self.tr.in_handler, true);
        self.scan_block(body, false);
        let sub_sites = std::mem::replace(&mut self.tr.sites, prev_sites);
        self.tr.in_handler = prev_h;
        self.fns
            .entry((self.file.clone(), format!("{}#{name}", self.owner)))
            .or_default()
            .extend(sub_sites);
    }

    fn scan_if(&mut self, toks: &[WebTok], cond_start: usize, cond_close: usize) -> usize {
        let (then_s, after_then) = stmt_slice(toks, cond_close + 1);
        let has_else = tok_ident(toks, after_then) == Some("else");
        let val = self.eval_cap(&toks[cond_start..cond_close]);
        if !has_else
            && then_s.iter().any(|t| t.is_ident("return"))
            && let Some(CapVal::Bool(cap, false)) = val
        {
            self.tr.active.push(GuardClaim {
                cap,
                behavior: self.hide(),
            });
            return after_then;
        }
        let (tc, ec) = CapVal::claims(val, self.hide());
        self.scan_claimed(tc, then_s);
        if !has_else {
            return after_then;
        }
        let (else_s, after_else) = stmt_slice(toks, after_then + 1);
        self.scan_claimed(ec, else_s);
        after_else
    }

    fn try_var_decl(&mut self, toks: &[WebTok], i: usize) -> Option<usize> {
        let name = tok_ident(toks, i + 1)?;
        let eq = skip_type_ann(toks, i + 2);
        if !tok_punct(toks, eq, b'=') {
            return None;
        }
        let stmt_end = find_top_level_stop(toks, eq + 1, b";", false);
        let rhs = &toks[eq + 1..stmt_end];
        if let Some((_, body, is_block)) = parse_arrow_fn(rhs)
            && !self.tr.in_handler
        {
            self.scan_local(name, if is_block { body } else { rhs });
            return Some(stmt_end + 1);
        }
        let val = self.eval_cap(rhs)?;
        self.scopes.last_mut()?.insert(name.into(), val);
        Some(stmt_end + 1)
    }

    fn try_cond_expr(&mut self, inner: &[WebTok]) -> bool {
        let (inner, hide) = (strip_outer_parens_and_ts(inner), self.hide());
        if let Some((q, c)) = find_top_level_ternary(inner)
            && let Some(val) = self.eval_cap(&inner[..q])
        {
            let (tc, fc) = CapVal::claims(Some(val), hide);
            self.scan_claimed(tc, &inner[q + 1..c]);
            self.scan_claimed(fc, &inner[c + 1..]);
            return true;
        }
        if let Some((lhs, rhs, _)) = split_binop(inner, b'&', b'&', false)
            && let (Some(tc), _) = CapVal::claims(self.eval_cap(lhs), hide)
        {
            self.scan_claimed(Some(tc), rhs);
            return true;
        }
        false
    }

    fn try_jsx(&mut self, toks: &[WebTok], lt_idx: usize) -> Option<usize> {
        if !tok_ident(toks, lt_idx + 1).is_some_and(is_jsx_tag) {
            return None;
        }
        let (mut idx, mut dis, mut handlers) = (lt_idx + 2, Vec::new(), Vec::new());
        while idx < toks.len() && !tok_punct(toks, idx, b'>') {
            if tok_punct(toks, idx, b'/') && tok_punct(toks, idx + 1, b'>') {
                idx += 1;
                break;
            }
            if let Some(attr) = tok_ident(toks, idx)
                && tok_punct(toks, idx + 1, b'=')
                && tok_punct(toks, idx + 2, b'{')
            {
                let close = matching_delim(toks, idx + 2, b'{', b'}')?;
                let val = &toks[idx + 3..close];
                if let Some(c) = disabled_claim(attr, self.eval_cap(val)) {
                    dis.push(c);
                } else if attr.starts_with("on") && attr.len() > 2 {
                    handlers.push(val);
                }
                idx = close + 1;
                continue;
            }
            idx += 1;
        }
        idx = (idx + 1).min(toks.len());
        let (prev_h, saved) = (
            std::mem::replace(&mut self.tr.in_handler, true),
            self.tr.active.len(),
        );
        self.tr.active.extend(dis);
        for val in handlers {
            let trimmed = strip_outer_parens_and_ts(val);
            if trimmed.len() == 1
                && let Some(h) = tok_ident(trimmed, 0)
            {
                self.emit_web(self.lex.line_of_offset(trimmed[0].offset), h);
            } else {
                self.scan_block(val, true);
            }
        }
        self.tr.active.truncate(saved);
        self.tr.in_handler = prev_h;
        Some(idx)
    }
}

fn match_ts_cap_lookup(toks: &[WebTok]) -> Option<CapRef> {
    if tok_ident(toks, 0) == Some("capabilityState")
        && let Some(open) = call_open_after_callee(toks, 0)
        && matching_delim(toks, open, b'(', b')') == Some(toks.len() - 1)
    {
        let args = split_top_level(&toks[open + 1..toks.len() - 1], b',', false);
        if let Some(cap_id) = args.get(1).and_then(|t| str_lit(t)) {
            return Some(CapRef::Wire(cap_id));
        }
    }
    let ip = toks.iter().position(|t| t.is_ident("items"))?;
    if ip >= 2
        && toks[..ip]
            .iter()
            .any(|t| matches!(t.ident(), Some("capabilities" | "caps")))
    {
        let mut k = ip + 1 + usize::from(tok_punct(toks, ip + 1, b'?'));
        k += usize::from(tok_punct(toks, k, b'.'));
        if tok_punct(toks, k, b'[')
            && let Some(close) = matching_delim(toks, k, b'[', b']')
            && close + 1 == toks.len()
        {
            return str_lit(&toks[k + 1..close]).map(CapRef::Wire);
        }
    }
    None
}

fn split_binop(
    toks: &[WebTok],
    c1: u8,
    c2: u8,
    is_eq: bool,
) -> Option<(&[WebTok], &[WebTok], bool)> {
    let mut d = Delims::default();
    for (i, t) in toks.iter().enumerate() {
        if d.is_top(false) && tok_punct(toks, i + 1, if is_eq { b'=' } else { c2 }) {
            if !is_eq && t.is_punct(c1) {
                return Some((&toks[..i], &toks[i + 2..], false));
            }
            if is_eq && (t.is_punct(c1) || t.is_punct(c2)) {
                let rhs = &toks[i + 2 + usize::from(tok_punct(toks, i + 2, b'='))..];
                return Some((&toks[..i], rhs, t.is_punct(c1)));
            }
        }
        d.step(t, false);
    }
    None
}

fn str_lit(toks: &[WebTok]) -> Option<String> {
    match &strip_outer_parens_and_ts(toks) {
        [t] => match &t.kind {
            WebTokKind::Str(s) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn stmt_slice(toks: &[WebTok], start: usize) -> (&[WebTok], usize) {
    if tok_punct(toks, start, b'{')
        && let Some(close) = matching_delim(toks, start, b'{', b'}')
    {
        return (&toks[start + 1..close], close + 1);
    }
    let end = find_top_level_stop(toks, start, b";", false);
    (&toks[start..end], (end + 1).min(toks.len()))
}

fn is_ignored_web(name: &str) -> bool {
    "fetch|createFetcher|capabilityState|useState|useEffect|useMemo|useCallback|useRef|encodeURIComponent|Boolean|String|Number|Array|Map|Set|void|console"
        .split('|')
        .any(|s| s == name)
}
