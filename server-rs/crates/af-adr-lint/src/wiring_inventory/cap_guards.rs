use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::Comma;
use syn::visit::{self, Visit};
use syn::{
    Expr, ExprAssign, ExprCall, ExprClosure, ExprIf, ExprMatch, ExprMethodCall, Item, Lit, Pat,
    Stmt,
};

use super::rust_extract::{
    FixedBindings, LiteralArgs, collect_rust_consts, collect_token_idents, extract_pat_ident,
    extract_rust_block_calls, has_test_or_cfg_test_attr,
};
use super::web_cap_guards::analyze_web_sources;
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
        let mut out = vec![];
        for r in &self.entry_reports {
            let Some(ui_behavior) = r.guarded.then_some(r.ui_behavior).flatten() else {
                continue;
            };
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
        out
    }
}

pub fn capability_enum_variant(cap_id: &str) -> String {
    let mut out = String::new();
    for p in cap_id.split(['.', '_']) {
        let mut c = p.chars();
        if let Some(f) = c.next() {
            out.push(f.to_ascii_uppercase());
            out.push_str(c.as_str());
        }
    }
    out
}

use GuardViolationReason::{MissingGuard, MissingUnavailableUiBehavior, NoEntryPointsFound};
use UnavailableUiBehavior::{Disabled, Hidden};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CapRef {
    Variant(String),
    Wire(String),
    GateResult(String, String),
}

impl CapRef {
    fn matches(&self, cap_id: &str) -> bool {
        match self {
            Self::Wire(w) => w == cap_id,
            Self::Variant(v) => v == &capability_enum_variant(cap_id),
            Self::GateResult(..) => false,
        }
    }
}

pub(super) type Beh = Option<UnavailableUiBehavior>;
pub(super) type Claim = (CapRef, Beh);
pub(super) type Site = (usize, CallTarget, Vec<Claim>);
pub(super) type FnKey = (String, String);
type Edge<'a> = (&'a str, &'a str, &'a Site);
type EpPaths = BTreeMap<(String, String, usize), (EntryPointCall, Vec<Vec<Claim>>)>;

#[derive(Debug, Clone)]
pub(super) enum CapVal {
    Bool(Vec<CapRef>, Vec<CapRef>),
    State(CapRef),
    Gate(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GateFn {
    Checks(CapRef, String),
    Returns(String),
}

fn push_uniq(dst: &mut Vec<CapRef>, src: Vec<CapRef>) {
    for x in src {
        if !dst.contains(&x) {
            dst.push(x);
        }
    }
}

fn with_beh(caps: Vec<CapRef>, beh: Beh) -> Vec<Claim> {
    caps.into_iter().map(|c| (c, beh)).collect()
}

impl CapVal {
    pub(super) fn single(c: CapRef, avail: bool) -> Self {
        if avail {
            Self::Bool(vec![c], vec![])
        } else {
            Self::Bool(vec![], vec![c])
        }
    }
    pub(super) fn not(v: Option<Self>) -> Option<Self> {
        match v? {
            Self::Bool(p, n) => Some(Self::Bool(n, p)),
            Self::State(_) | Self::Gate(_) => None,
        }
    }
    fn uses_gate(&self) -> bool {
        match self {
            Self::Bool(p, n) => p
                .iter()
                .chain(n)
                .any(|cap| matches!(cap, CapRef::GateResult(..))),
            Self::State(_) => false,
            Self::Gate(_) => true,
        }
    }
    fn pair(v: Option<Self>) -> (Vec<CapRef>, Vec<CapRef>) {
        match v {
            Some(Self::Bool(p, n)) => (p, n),
            _ => (vec![], vec![]),
        }
    }
    pub(super) fn comb(is_or: bool, l: Option<Self>, r: Option<Self>) -> Option<Self> {
        if l.is_none() && r.is_none() {
            return None;
        }
        let ((mut lp, mut ln), (rp, rn)) = (Self::pair(l), Self::pair(r));
        if is_or {
            lp.retain(|x| rp.contains(x));
            push_uniq(&mut ln, rn);
        } else {
            push_uniq(&mut lp, rp);
            ln.retain(|x| rn.contains(x));
        }
        (!lp.is_empty() || !ln.is_empty()).then_some(Self::Bool(lp, ln))
    }
    pub(super) fn claims(v: Option<Self>, b: Beh) -> (Vec<Claim>, Vec<Claim>) {
        let (p, n) = Self::pair(v);
        (with_beh(p, b), with_beh(n, b))
    }
}

pub(super) fn disabled_claims(name: &str, val: Option<CapVal>) -> Vec<Claim> {
    let (p, n) = CapVal::pair(val);
    let caps = match name {
        "disabled" | "aria-disabled" => n,
        "enabled" => p,
        _ => vec![],
    };
    with_beh(caps, Some(Disabled))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CallTarget {
    Http(String, String),
    Fn(String, String, bool),
}

#[derive(Debug, Clone, Default)]
pub struct ClientGuardInventory {
    pub(super) rust_fns: BTreeMap<FnKey, Vec<Site>>,
    pub(super) rust_terminals: BTreeSet<FnKey>,
    pub(super) rust_gates: BTreeMap<String, GateFn>,
    pub(super) rust_definitions: BTreeMap<String, usize>,
    pub(super) rust_macro_idents: BTreeSet<String>,
    pub(super) web_fns: BTreeMap<FnKey, Vec<Site>>,
}

pub fn collect_repo_guard_inventory(repo_root: &Path) -> Result<ClientGuardInventory, String> {
    let rs = super::collect_gpui_src_roots(repo_root)?;
    let rs_refs: Vec<&str> = rs.iter().map(String::as_str).collect();
    let mut files = collect_repo_sources(repo_root, &rs_refs, &["rs"], is_skipped_rust_path)?;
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

enum PathQuery<'a> {
    Collect(&'a mut Vec<(EntryPointCall, Vec<Claim>)>),
    AllGuarded(&'a str),
}

struct Walk<'a> {
    callers: &'a BTreeMap<(&'a str, &'a str), Vec<Edge<'a>>>,
    terminals: &'a BTreeSet<FnKey>,
    req: (&'a str, &'a str, &'a str),
    visited: BTreeSet<(&'a str, &'a str)>,
    query: PathQuery<'a>,
}

impl<'a> Walk<'a> {
    fn step(&mut self, file: &'a str, sym: &'a str, line: usize, acc: Vec<Claim>) -> bool {
        if let PathQuery::AllGuarded(cap_id) = &self.query
            && acc
                .iter()
                .any(|(cap, behavior)| behavior.is_some() && cap.matches(cap_id))
        {
            return true;
        }
        if !self.visited.insert((file, sym)) {
            return true;
        }
        let gpui = self.req.0 == "gpui";
        let (mut seen, mut stepped) = (BTreeSet::new(), false);
        if self.visited.len() <= 16
            && !(gpui && self.terminals.contains(&(file.into(), sym.into())))
        {
            let k1 = if gpui { ("", sym) } else { (file, sym) };
            let k2 = gpui
                .then(|| sym.rsplit_once("::").map(|(_, s)| s))
                .flatten()
                .filter(|s| !is_bare_trait(s))
                .map(|s| ("", s));
            for k in [Some(k1), k2].into_iter().flatten() {
                for &(cf, cs, site) in self.callers.get(&k).into_iter().flatten() {
                    if seen.insert((cf, cs, site.0, &site.2)) && !self.visited.contains(&(cf, cs)) {
                        stepped = true;
                        let mut next = acc.clone();
                        next.extend(site.2.iter().cloned());
                        if !self.step(cf, cs, site.0, next) {
                            return false;
                        }
                    }
                }
            }
        }
        if !stepped {
            let PathQuery::Collect(out) = &mut self.query else {
                return false;
            };
            let ep = EntryPointCall {
                client: self.req.0.into(),
                source_file: file.into(),
                entry_symbol: sym.into(),
                method: self.req.1.into(),
                path: self.req.2.into(),
                line,
            };
            out.push((ep, acc));
        }
        self.visited.remove(&(file, sym));
        true
    }
}

fn is_bare_trait(s: &str) -> bool {
    matches!(s, "render" | "fmt" | "default" | "drop")
}

impl ClientGuardInventory {
    pub fn from_sources(files: &BTreeMap<String, String>) -> Result<Self, String> {
        let mut inv = Self::default();
        let rust_files: Vec<(&str, &str)> = files
            .iter()
            .filter(|(rel, _)| rel.ends_with(".rs") && !is_skipped_rust_path(rel))
            .map(|(rel, src)| (rel.as_str(), src.as_str()))
            .collect();
        let rust_parts = super::map_parallel_bounded(&rust_files, &|(rel, src)| {
            analyze_rust_file_local(src, rel)
        })?;
        for guards in rust_parts {
            merge_rust_guard_part(&mut inv, guards);
        }
        inv.resolve_rust_gates();
        analyze_web_sources(files, &mut inv.web_fns)?;
        Ok(inv)
    }

    fn gate_capability(&self, gate: &str, result: &str) -> Option<CapRef> {
        let mut name = gate;
        for _ in 0..=self.rust_gates.len() {
            let method = name.rsplit("::").next()?.split('#').next()?;
            if self.rust_definitions.get(method) != Some(&1)
                || self.rust_macro_idents.contains(method)
            {
                return None;
            }
            match self.rust_gates.get(name)? {
                GateFn::Checks(cap, denied) => return (denied != result).then(|| cap.clone()),
                GateFn::Returns(next) => name = next,
            }
        }
        None
    }

    pub(super) fn resolve_rust_gates(&mut self) {
        let mut rust_fns = std::mem::take(&mut self.rust_fns);
        for (_, _, claims) in rust_fns.values_mut().flatten() {
            claims.retain_mut(|(cap, _)| {
                let CapRef::GateResult(gate, result) = cap else {
                    return true;
                };
                match self.gate_capability(gate, result) {
                    Some(found) => {
                        *cap = found;
                        true
                    }
                    None => false,
                }
            });
        }
        self.rust_fns = rust_fns;
    }

    pub fn entry_points_for(&self, client: &str, method: &str, path: &str) -> Vec<EntryPointCall> {
        self.resolve_paths(client, method, path)
            .into_iter()
            .map(|(e, _)| e)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn audit_endpoint(
        &self,
        client: &str,
        method: &str,
        path: &str,
        cap_id: &str,
    ) -> CapabilityGuardAudit {
        let mut by_ep: EpPaths = BTreeMap::new();
        for (e, claims) in self.resolve_paths(client, method, path) {
            by_ep
                .entry((e.source_file.clone(), e.entry_symbol.clone(), e.line))
                .or_insert((e, vec![]))
                .1
                .push(claims);
        }
        let missing_reason = by_ep.is_empty().then_some(NoEntryPointsFound);
        let mut entry_reports = vec![];
        for (entry, paths) in by_ep.into_values() {
            let (mut miss_cap, mut miss_ui, mut beh) = (false, false, None);
            for claims in &paths {
                let (mut found, mut path_beh) = (false, None);
                for c in claims {
                    if c.0.matches(cap_id) {
                        found = true;
                        path_beh = path_beh.or(c.1);
                    }
                }
                if !found {
                    miss_cap = true;
                } else if let Some(b) = path_beh {
                    beh = beh.or(Some(b));
                } else {
                    miss_ui = true;
                }
            }
            let violation = miss_cap
                .then_some(MissingGuard)
                .or_else(|| miss_ui.then_some(MissingUnavailableUiBehavior));
            let guarded = violation.is_none() && beh.is_some();
            entry_reports.push(EntryPointGuardReport {
                entry,
                cap_id: cap_id.into(),
                guarded,
                ui_behavior: guarded.then_some(beh).flatten(),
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
        let mut parts = vec![];
        for r in &audit.entry_reports {
            if !r.guarded {
                parts.push(format!(
                    "{}:{}#{} ({:?})",
                    r.entry.source_file,
                    r.entry.line,
                    r.entry.entry_symbol,
                    r.violation.unwrap_or(MissingGuard)
                ));
            }
        }
        let details = audit
            .missing_reason
            .map_or_else(|| parts.join(", "), |r| format!("{r:?}"));
        Err(format!(
            "unguarded capability {cap_id} for {client} {method} {path}: {details}"
        ))
    }

    fn resolve_paths(
        &self,
        client: &str,
        method: &str,
        path: &str,
    ) -> Vec<(EntryPointCall, Vec<Claim>)> {
        let mut out = vec![];
        self.walk_paths(client, method, path, PathQuery::Collect(&mut out));
        out
    }

    pub fn endpoint_is_guarded(
        &self,
        client: &str,
        method: &str,
        path: &str,
        cap_id: &str,
    ) -> bool {
        self.walk_paths(client, method, path, PathQuery::AllGuarded(cap_id))
    }

    fn walk_paths(&self, client: &str, method: &str, path: &str, query: PathQuery<'_>) -> bool {
        let src_fns = match client {
            "gpui" => &self.rust_fns,
            "web" => &self.web_fns,
            _ => return false,
        };
        let mut callers: BTreeMap<(&str, &str), Vec<Edge<'_>>> = BTreeMap::new();
        let mut roots = vec![];
        for ((f, sym), sites) in src_fns {
            for site in sites {
                match &site.1 {
                    CallTarget::Http(m, p) if m == method && p == path => {
                        roots.push((f.as_str(), sym.as_str(), site))
                    }
                    CallTarget::Fn(file, cs, bare) => {
                        callers.entry((file, cs)).or_default().push((f, sym, site));
                        if *bare
                            && file.is_empty()
                            && let Some((_, s)) = cs.rsplit_once("::")
                            && !is_bare_trait(s)
                        {
                            callers.entry(("", s)).or_default().push((f, sym, site));
                        }
                    }
                    CallTarget::Http(..) => {}
                }
            }
        }
        let mut w = Walk {
            callers: &callers,
            terminals: &self.rust_terminals,
            req: (client, method, path),
            visited: BTreeSet::new(),
            query,
        };
        !roots.is_empty()
            && roots
                .into_iter()
                .all(|(f, sym, site)| w.step(f, sym, site.0, site.2.clone()))
    }
}

pub(super) fn add_sites(
    map: &mut BTreeMap<FnKey, Vec<Site>>,
    file: &str,
    sym: String,
    sites: Vec<Site>,
) {
    map.entry((file.into(), sym)).or_default().extend(sites);
}

fn scope_assign(
    scopes: &mut [BTreeMap<String, Option<CapVal>>],
    name: String,
    val: Option<CapVal>,
) {
    if let Some(slot) = scopes.iter_mut().rev().find_map(|s| s.get_mut(&name)) {
        *slot = val;
    } else if let Some(top) = scopes.last_mut() {
        top.insert(name, val);
    }
}

#[derive(Default)]
pub(super) struct Tracker {
    http: BTreeMap<(usize, usize), Vec<ClientHttpCall>>,
    pub(super) active: Vec<Claim>,
    pub(super) in_handler: bool,
    pub(super) sites: Vec<Site>,
}

impl Tracker {
    pub(super) fn new(calls: Vec<(ClientHttpCall, (usize, usize))>, in_handler: bool) -> Self {
        let mut http: BTreeMap<(usize, usize), Vec<ClientHttpCall>> = BTreeMap::new();
        for (c, k) in calls {
            http.entry(k).or_default().push(c);
        }
        Self {
            http,
            in_handler,
            ..Default::default()
        }
    }
    fn hide(&self) -> Beh {
        (!self.in_handler).then_some(Hidden)
    }
    pub(super) fn push(&mut self, claims: Vec<Claim>) -> usize {
        let s = self.active.len();
        self.active.extend(claims);
        s
    }
    pub(super) fn emit(&mut self, line: usize, t: CallTarget) {
        self.sites.push((line, t, self.active.clone()));
    }
    pub(super) fn take_http(&mut self, key: (usize, usize)) {
        for c in self.http.remove(&key).unwrap_or_default() {
            self.emit(c.line, CallTarget::Http(c.method, c.path));
        }
    }
    pub(super) fn start_sub(&mut self) -> (Vec<Site>, bool) {
        (
            std::mem::take(&mut self.sites),
            std::mem::replace(&mut self.in_handler, true),
        )
    }
    pub(super) fn end_sub(&mut self, prev: (Vec<Site>, bool)) -> Vec<Site> {
        self.in_handler = prev.1;
        std::mem::replace(&mut self.sites, prev.0)
    }
    pub(super) fn finish(&mut self) -> Vec<Site> {
        self.active.clear();
        for c in std::mem::take(&mut self.http).into_values().flatten() {
            self.emit(c.line, CallTarget::Http(c.method, c.path));
        }
        std::mem::take(&mut self.sites)
    }
}

pub(super) fn merge_rust_guard_part(inv: &mut ClientGuardInventory, part: ClientGuardInventory) {
    for (k, v) in part.rust_fns {
        inv.rust_fns.entry(k).or_default().extend(v);
    }
    inv.rust_terminals.extend(part.rust_terminals);
    inv.rust_gates.extend(part.rust_gates);
    for (name, count) in part.rust_definitions {
        *inv.rust_definitions.entry(name).or_insert(0) += count;
    }
    inv.rust_macro_idents.extend(part.rust_macro_idents);
}

pub(super) fn analyze_rust_ast_local(
    file: &syn::File,
    consts: &BTreeMap<String, Vec<String>>,
    sf: &str,
) -> ClientGuardInventory {
    let literal_args = LiteralArgs::collect(file);
    let mut inv = ClientGuardInventory {
        rust_definitions: literal_args.definitions.clone(),
        ..Default::default()
    };
    RsFileV {
        file: sf.into(),
        consts: consts.clone(),
        literal_args,
        fields: BTreeMap::new(),
        prefix: vec![],
        inv: &mut inv,
    }
    .visit_file(file);
    inv
}

fn analyze_rust_file_local(src: &str, sf: &str) -> Result<ClientGuardInventory, String> {
    let file = syn::parse_file(src).map_err(|e| format!("parse {sf}: {e}"))?;
    let consts = collect_rust_consts(&file.items);
    Ok(analyze_rust_ast_local(&file, &consts, sf))
}

fn field_type_ident(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(tp) => {
            let seg = tp.path.segments.last()?;
            let id = seg.ident.to_string();
            if matches!(
                id.as_str(),
                "Option" | "Arc" | "Rc" | "Box" | "Mutex" | "Entity"
            ) && let syn::PathArguments::AngleBracketed(ab) = &seg.arguments
                && let Some(syn::GenericArgument::Type(inner)) = ab.args.first()
            {
                return field_type_ident(inner);
            }
            Some(id)
        }
        syn::Type::Reference(tr) => field_type_ident(&tr.elem),
        _ => None,
    }
}

fn sig_is_ui(sig: &syn::Signature, is_render: bool) -> bool {
    if is_render {
        return true;
    }
    let syn::ReturnType::Type(_, ty) = &sig.output else {
        return false;
    };
    if let syn::Type::Path(tp) = ty.as_ref()
        && let Some(segment) = tp.path.segments.last()
        && segment.ident == "Option"
        && let syn::PathArguments::AngleBracketed(args) = &segment.arguments
        && args.args.len() == 1
        && let Some(syn::GenericArgument::Type(syn::Type::Path(inner))) = args.args.first()
    {
        return matches!(
            last_ident(&inner.path).as_deref(),
            Some("AnyElement" | "Div" | "Stateful")
        );
    }
    let out = match ty.as_ref() {
        syn::Type::Path(tp) => last_ident(&tp.path).unwrap_or_default(),
        syn::Type::ImplTrait(it) => it
            .bounds
            .iter()
            .filter_map(|b| match b {
                syn::TypeParamBound::Trait(t) => last_ident(&t.path),
                _ => None,
            })
            .collect(),
        _ => String::new(),
    };
    ["IntoElement", "AnyElement", "Div", "Stateful"]
        .iter()
        .any(|k| out.contains(k))
}

struct RsFileV<'a> {
    file: String,
    consts: BTreeMap<String, Vec<String>>,
    literal_args: LiteralArgs,
    fields: BTreeMap<(String, String), String>,
    prefix: Vec<String>,
    inv: &'a mut ClientGuardInventory,
}

impl RsFileV<'_> {
    fn scan_fn(
        &mut self,
        ty: Option<&str>,
        name: &str,
        sig: &syn::Signature,
        block: &syn::Block,
        is_render: bool,
        env: &BTreeMap<String, Vec<String>>,
    ) {
        let pfx = if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}::", self.prefix.join("::"))
        };
        let sym = ty.map_or_else(|| format!("{pfx}{name}"), |t| format!("{pfx}{t}::{name}"));
        if is_render && name == "render" {
            self.inv
                .rust_terminals
                .insert((self.file.clone(), sym.clone()));
        }
        let calls = extract_rust_block_calls(&self.file, env, block)
            .into_iter()
            .map(|(c, col)| {
                let l = c.line;
                (c, (l, col))
            })
            .collect();
        let mut v = RsFnV {
            tr: Tracker::new(calls, !sig_is_ui(sig, is_render)),
            cur_sym: sym.clone(),
            impl_ty: ty.map(Into::into),
            prefix: pfx,
            fields: &self.fields,
            fixed: FixedBindings::collect(sig, block),
            scopes: vec![
                sig.inputs
                    .iter()
                    .filter_map(|arg| match arg {
                        syn::FnArg::Typed(arg) => extract_pat_ident(&arg.pat).map(|id| (id, None)),
                        syn::FnArg::Receiver(_) => None,
                    })
                    .collect(),
            ],
            local_handlers: BTreeSet::new(),
            extra_fns: vec![],
        };
        let gates = v.gate_results(&sym, block);
        v.visit_block(block);
        let sites = v.tr.finish();
        add_sites(&mut self.inv.rust_fns, &self.file, sym, sites);
        for (ss, st) in v.extra_fns {
            add_sites(&mut self.inv.rust_fns, &self.file, ss, st);
        }
        self.inv.rust_gates.extend(gates);
    }
}

impl<'ast> Visit<'ast> for RsFileV<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Struct(st) => {
                let sname = st.ident.to_string();
                for f in &st.fields {
                    if let Some(id) = &f.ident
                        && let Some(ty) = field_type_ident(&f.ty)
                    {
                        self.fields.insert((sname.clone(), id.to_string()), ty);
                    }
                }
            }
            Item::Mod(m) if !has_test_or_cfg_test_attr(&m.attrs) => {
                self.prefix.push(m.ident.to_string());
                visit::visit_item_mod(self, m);
                self.prefix.pop();
            }
            Item::Fn(f) if !has_test_or_cfg_test_attr(&f.attrs) => {
                let env = self.consts.clone();
                self.scan_fn(
                    None,
                    &f.sig.ident.to_string(),
                    &f.sig,
                    &f.block,
                    false,
                    &env,
                )
            }
            Item::Impl(imp) if !has_test_or_cfg_test_attr(&imp.attrs) => {
                let ty = match imp.self_ty.as_ref() {
                    syn::Type::Path(tp) => last_ident(&tp.path).unwrap_or_else(|| "Impl".into()),
                    _ => "Impl".into(),
                };
                let is_render = imp.trait_.as_ref().is_some_and(|(_, p, _)| {
                    last_ident(p).is_some_and(|s| s == "Render" || s == "RenderOnce")
                });
                for item in &imp.items {
                    match item {
                        syn::ImplItem::Fn(m) if !has_test_or_cfg_test_attr(&m.attrs) => {
                            let env = self.literal_args.method_env(&self.consts, imp, m);
                            self.scan_fn(
                                Some(&ty),
                                &m.sig.ident.to_string(),
                                &m.sig,
                                &m.block,
                                is_render,
                                &env,
                            );
                        }
                        syn::ImplItem::Macro(m) if !has_test_or_cfg_test_attr(&m.attrs) => {
                            collect_token_idents(
                                m.mac.tokens.clone(),
                                &mut self.inv.rust_macro_idents,
                            );
                        }
                        _ => {}
                    }
                }
            }
            Item::Macro(m) if !has_test_or_cfg_test_attr(&m.attrs) => {
                collect_token_idents(m.mac.tokens.clone(), &mut self.inv.rust_macro_idents);
            }
            Item::Mod(_) | Item::Fn(_) | Item::Impl(_) => {}
            _ => visit::visit_item(self, item),
        }
    }
}

struct RsFnV<'a> {
    tr: Tracker,
    cur_sym: String,
    impl_ty: Option<String>,
    prefix: String,
    fields: &'a BTreeMap<(String, String), String>,
    fixed: FixedBindings,
    scopes: Vec<BTreeMap<String, Option<CapVal>>>,
    local_handlers: BTreeSet<String>,
    extra_fns: Vec<(String, Vec<Site>)>,
}

impl RsFnV<'_> {
    fn eval_cap(&self, expr: &Expr) -> Option<CapVal> {
        match unwrap_expr(expr) {
            Expr::Path(ep) => {
                let id = ep.path.get_ident()?.to_string();
                self.scopes
                    .iter()
                    .rev()
                    .find_map(|s| s.get(&id).cloned())
                    .flatten()
            }
            Expr::Unary(eu) if matches!(eu.op, syn::UnOp::Not(_)) => {
                CapVal::not(self.eval_cap(&eu.expr))
            }
            Expr::Binary(eb) => match eb.op {
                syn::BinOp::And(_) | syn::BinOp::Or(_) => CapVal::comb(
                    matches!(eb.op, syn::BinOp::Or(_)),
                    self.eval_cap(&eb.left),
                    self.eval_cap(&eb.right),
                ),
                syn::BinOp::Eq(_) | syn::BinOp::Ne(_) => {
                    let eq = matches!(eb.op, syn::BinOp::Eq(_));
                    [(&*eb.left, &*eb.right), (&*eb.right, &*eb.left)]
                        .into_iter()
                        .find_map(|(a, b)| match self.eval_cap(a)? {
                            CapVal::State(c) => Some(CapVal::single(c, state_lit_avail(b)? == eq)),
                            CapVal::Gate(gate) => Some(CapVal::single(
                                CapRef::GateResult(gate, enum_variant(b)?),
                                eq,
                            )),
                            CapVal::Bool(..) => None,
                        })
                }
                _ => None,
            },
            Expr::Macro(em) if em.mac.path.is_ident("matches") => {
                let (lhs, pat) = parse_matches_macro(&em.mac.tokens)?;
                let CapVal::State(c) = self.eval_cap(&lhs)? else {
                    return None;
                };
                if pat_avail(&pat) {
                    Some(CapVal::single(c, true))
                } else if pat_unavail(&pat) {
                    Some(CapVal::single(c, false))
                } else {
                    None
                }
            }
            Expr::MethodCall(mc) => {
                let m = mc.method.to_string();
                if let Some(v) = cap_fn(&m, &mc.args) {
                    return Some(v);
                }
                if m == "get"
                    && let Some(c) = mc.args.first().and_then(extract_cap_ref)
                    && (recv_has_cap_name(&mc.receiver) || matches!(c, CapRef::Variant(_)))
                {
                    return Some(CapVal::State(c));
                }
                if m == "is_available" {
                    return match self.eval_cap(&mc.receiver) {
                        Some(CapVal::State(c)) => Some(CapVal::single(c, true)),
                        _ => None,
                    };
                }
                self.self_method_sym(mc).map(CapVal::Gate)
            }
            Expr::Call(ec) => match ec.func.as_ref() {
                Expr::Path(ep) => cap_fn(&last_ident(&ep.path)?, &ec.args),
                _ => None,
            },
            _ => None,
        }
    }

    fn self_method_sym(&self, mc: &ExprMethodCall) -> Option<String> {
        let on_self =
            matches!(unwrap_expr(&mc.receiver), Expr::Path(ep) if ep.path.is_ident("self"));
        let ty = self.impl_ty.as_ref().filter(|_| on_self)?;
        Some(format!("{}{ty}::{}", self.prefix, mc.method))
    }

    fn gate_results(&self, sym: &str, block: &syn::Block) -> Vec<(String, GateFn)> {
        if let Some(Stmt::Expr(Expr::If(first), _)) = block.stmts.first()
            && first.attrs.is_empty()
            && let Some(CapVal::Bool(_, missing)) = self.eval_cap(&first.cond)
            && let [cap] = missing.as_slice()
            && !matches!(cap, CapRef::GateResult(..))
            && let [Stmt::Expr(Expr::Return(ret), _)] = first.then_branch.stmts.as_slice()
            && ret.attrs.is_empty()
            && let Some(denied) = ret.expr.as_deref().and_then(enum_variant)
        {
            return vec![(sym.into(), GateFn::Checks(cap.clone(), denied))];
        }
        let mut early_exit = EarlyExit::default();
        early_exit.visit_block(block);
        let Some(Stmt::Expr(tail, None)) = block.stmts.last() else {
            return vec![];
        };
        if early_exit.found {
            return vec![];
        }
        let called = |expr: &Expr| match unwrap_expr(expr) {
            Expr::MethodCall(mc) => self.self_method_sym(mc),
            Expr::Path(ep) => {
                let id = ep.path.get_ident()?.to_string();
                let init = block.stmts.iter().find_map(|stmt| match stmt {
                    Stmt::Local(loc) if extract_pat_ident(&loc.pat).as_ref() == Some(&id) => {
                        loc.init.as_ref()
                    }
                    _ => None,
                })?;
                match unwrap_expr(&init.expr) {
                    Expr::MethodCall(mc) if self.fixed.contains(&id) => self.self_method_sym(mc),
                    _ => None,
                }
            }
            _ => None,
        };
        match unwrap_expr(tail) {
            Expr::Tuple(tuple) => tuple
                .elems
                .iter()
                .enumerate()
                .filter_map(|(at, elem)| {
                    Some((format!("{sym}#{at}"), GateFn::Returns(called(elem)?)))
                })
                .collect(),
            other => called(other)
                .map(|next| (sym.into(), GateFn::Returns(next)))
                .into_iter()
                .collect(),
        }
    }

    fn disabled_guards(&self, mut expr: &Expr) -> Vec<Claim> {
        let mut guards = vec![];
        while let Expr::MethodCall(mc) = expr {
            if let Some(a) = mc.args.first() {
                guards.extend(disabled_claims(&mc.method.to_string(), self.eval_cap(a)));
            }
            expr = &mc.receiver;
        }
        guards
    }

    fn qualify(&self, sym: &str) -> String {
        if let (Some(rest), Some(ty)) = (sym.strip_prefix("Self::"), &self.impl_ty) {
            format!("{}{ty}::{rest}", self.prefix)
        } else {
            sym.into()
        }
    }

    fn receiver_sym(&self, recv: &Expr, m: &str) -> (String, bool) {
        let ty = match unwrap_expr(recv) {
            Expr::Path(ep) if ep.path.is_ident("self") => self.impl_ty.as_ref(),
            Expr::Field(ef) if matches!(unwrap_expr(&ef.base), Expr::Path(ep) if ep.path.is_ident("self")) => {
                if let (Some(t), syn::Member::Named(fid)) = (&self.impl_ty, &ef.member) {
                    self.fields.get(&(t.clone(), fid.to_string()))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(t) = ty {
            (format!("{}{t}::{m}", self.prefix), false)
        } else {
            (m.into(), !is_bare_trait(m))
        }
    }

    fn if_claims(&self, e_if: &ExprIf) -> (Vec<Claim>, Vec<Claim>) {
        let hide = self.tr.hide();
        match unwrap_expr(&e_if.cond) {
            Expr::Let(el) if pat_avail(&el.pat) => match self.eval_cap(&el.expr) {
                Some(CapVal::State(c)) => (with_beh(vec![c], hide), vec![]),
                _ => (vec![], vec![]),
            },
            _ => CapVal::claims(self.eval_cap(&e_if.cond), hide),
        }
    }

    fn emit_rust(&mut self, line: usize, sym: String, bare: bool) {
        if !is_ignored_rust(sym.rsplit("::").next().unwrap_or(&sym)) {
            self.tr.emit(line, CallTarget::Fn(String::new(), sym, bare));
        }
    }
}

impl<'ast> Visit<'ast> for RsFnV<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if !matches!(item, Item::Fn(f) if has_test_or_cfg_test_attr(&f.attrs)) {
            visit::visit_item(self, item);
        }
    }
    fn visit_expr_closure(&mut self, ec: &'ast ExprClosure) {
        let p = std::mem::replace(&mut self.tr.in_handler, true);
        visit::visit_expr_closure(self, ec);
        self.tr.in_handler = p;
    }
    fn visit_expr_assign(&mut self, ea: &'ast ExprAssign) {
        visit::visit_expr_assign(self, ea);
        if let Expr::Path(ep) = unwrap_expr(&ea.left)
            && let Some(id) = ep.path.get_ident()
        {
            let val = self.eval_cap(&ea.right).filter(|val| !val.uses_gate());
            scope_assign(&mut self.scopes, id.to_string(), val);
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
            {
                self.visit_expr_if(e_if);
                self.tr.active.extend(self.if_claims(e_if).1);
                continue;
            }
            if let Stmt::Local(loc) = stmt
                && let (Some(init), Some(id)) = (&loc.init, extract_pat_ident(&loc.pat))
            {
                if matches!(unwrap_expr(&init.expr), Expr::Closure(_))
                    || matches!(unwrap_expr(&init.expr), Expr::MethodCall(mc) if mc.method == "listener")
                {
                    let sub_sym = format!("{}#{id}", self.cur_sym);
                    self.local_handlers.insert(id);
                    let prev = self.tr.start_sub();
                    self.visit_expr(&init.expr);
                    let st = self.tr.end_sub(prev);
                    self.extra_fns.push((sub_sym, st));
                    continue;
                }
                let val = self
                    .eval_cap(&init.expr)
                    .filter(|val| !val.uses_gate() || self.fixed.contains(&id));
                if let Some(top) = self.scopes.last_mut() {
                    top.insert(id, val);
                }
            }
            if let Stmt::Local(loc) = stmt
                && let (Some(init), Pat::Tuple(tuple)) = (&loc.init, &loc.pat)
            {
                let gate = match self.eval_cap(&init.expr) {
                    Some(CapVal::Gate(gate)) => Some(gate),
                    _ => None,
                };
                if let Some(top) = self.scopes.last_mut() {
                    for (at, elem) in tuple.elems.iter().enumerate() {
                        if let Some(id) = extract_pat_ident(elem) {
                            let val = gate
                                .as_ref()
                                .filter(|_| self.fixed.contains(&id))
                                .map(|gate| CapVal::Gate(format!("{gate}#{at}")));
                            top.insert(id, val);
                        }
                    }
                }
            }
            self.visit_stmt(stmt);
        }
        self.tr.active.truncate(saved);
        self.scopes.pop();
    }

    fn visit_expr_if(&mut self, e_if: &'ast ExprIf) {
        self.visit_expr(&e_if.cond);
        let (tc, ec) = self.if_claims(e_if);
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
            let claims = match &scr {
                Some(CapVal::State(c)) if pat_avail(&arm.pat) => with_beh(vec![c.clone()], hide),
                Some(CapVal::Bool(p, _)) if matches!(&arm.pat, Pat::Lit(pl) if matches!(&pl.lit, Lit::Bool(b) if b.value)) => {
                    with_beh(p.clone(), hide)
                }
                _ => vec![],
            };
            let s = self.tr.push(claims);
            self.visit_expr(&arm.body);
            self.tr.active.truncate(s);
        }
    }

    fn visit_expr_method_call(&mut self, mc: &'ast ExprMethodCall) {
        let sp = mc.span().start();
        self.tr.take_http((sp.line, sp.column));
        let m = mc.method.to_string();
        if (m == "when" || m == "when_some") && mc.args.len() >= 2 {
            self.visit_expr(&mc.receiver);
            self.visit_expr(&mc.args[0]);
            let tc = if m == "when" {
                CapVal::claims(self.eval_cap(&mc.args[0]), self.tr.hide()).0
            } else {
                vec![]
            };
            let s = self.tr.push(tc);
            match unwrap_expr(&mc.args[1]) {
                Expr::Closure(ec) => self.visit_expr(&ec.body),
                _ => self.visit_expr(&mc.args[1]),
            }
            self.tr.active.truncate(s);
            return;
        }
        if m == "listener"
            && let Some(Expr::Path(ep)) = mc.args.first()
        {
            let q = self.qualify(&path_str(&ep.path));
            self.emit_rust(sp.line, q, true);
        }
        let is_hook = matches!(m.as_str(), "on_click" | "on_mouse_down" | "on_action");
        let chain_d = if is_hook {
            self.disabled_guards(&mc.receiver)
        } else {
            vec![]
        };
        let (tsym, bare) = self.receiver_sym(&mc.receiver, &m);
        self.emit_rust(sp.line, tsym, bare);
        self.visit_expr(&mc.receiver);
        let (prev, saved) = (self.tr.in_handler, self.tr.active.len());
        if is_hook {
            self.tr.in_handler = true;
            self.tr.active.extend(chain_d);
            if let Some(arg) = mc.args.first()
                && let Expr::Path(ep) = unwrap_expr(arg)
                && let Some(id) = ep.path.get_ident()
                && self.local_handlers.contains(&id.to_string())
            {
                self.emit_rust(sp.line, format!("{}#{id}", self.cur_sym), false);
            }
        }
        for arg in &mc.args {
            self.visit_expr(arg);
        }
        self.tr.active.truncate(saved);
        self.tr.in_handler = prev;
    }

    fn visit_expr_call(&mut self, ec: &'ast ExprCall) {
        let sp = ec.span().start();
        self.tr.take_http((sp.line, sp.column));
        if let Expr::Path(ep) = ec.func.as_ref() {
            if let Some(id) = ep.path.get_ident()
                && self.local_handlers.contains(&id.to_string())
            {
                self.emit_rust(sp.line, format!("{}#{id}", self.cur_sym), false);
            } else if !ep.path.get_ident().is_some_and(|id| {
                self.scopes
                    .first()
                    .is_some_and(|args| args.contains_key(&id.to_string()))
            }) {
                let q = self.qualify(&path_str(&ep.path));
                self.emit_rust(sp.line, q, true);
            }
        }
        visit::visit_expr_call(self, ec);
    }
}

#[derive(Default)]
struct EarlyExit {
    found: bool,
}

impl<'ast> Visit<'ast> for EarlyExit {
    fn visit_expr_return(&mut self, _: &'ast syn::ExprReturn) {
        self.found = true;
    }
    fn visit_expr_try(&mut self, _: &'ast syn::ExprTry) {
        self.found = true;
    }
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {
        self.found = true;
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.found |= !mac.path.is_ident("matches");
    }
    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}
}

fn enum_variant(expr: &Expr) -> Option<String> {
    match unwrap_expr(expr) {
        Expr::Path(ep) if ep.path.segments.len() >= 2 => {
            last_ident(&ep.path).filter(|name| name.chars().any(char::is_lowercase))
        }
        _ => None,
    }
}

fn path_str(p: &syn::Path) -> String {
    p.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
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

fn state_lit_avail(expr: &Expr) -> Option<bool> {
    let e = match unwrap_expr(expr) {
        Expr::Call(ec) if matches!(ec.func.as_ref(), Expr::Path(p) if last_ident(&p.path).as_deref() == Some("Some")) => {
            unwrap_expr(ec.args.first()?)
        }
        other => other,
    };
    let Expr::Path(ep) = e else { return None };
    match last_ident(&ep.path)?.as_str() {
        "Available" => Some(true),
        "Unavailable" => Some(false),
        _ => None,
    }
}

fn is_cap_name(s: &str) -> bool {
    matches!(s, "capabilities" | "caps" | "items")
}

fn recv_has_cap_name(expr: &Expr) -> bool {
    match unwrap_expr(expr) {
        Expr::Field(ef) => {
            matches!(&ef.member, syn::Member::Named(i) if is_cap_name(&i.to_string()))
                || recv_has_cap_name(&ef.base)
        }
        Expr::MethodCall(mc) => {
            matches!(mc.method.to_string().as_str(), "capabilities" | "items")
                || recv_has_cap_name(&mc.receiver)
        }
        Expr::Path(ep) => ep
            .path
            .segments
            .iter()
            .any(|s| is_cap_name(&s.ident.to_string())),
        _ => false,
    }
}

fn cap_fn(name: &str, args: &Punctuated<Expr, Comma>) -> Option<CapVal> {
    let cap = args.iter().find_map(extract_cap_ref)?;
    match name {
        "is_capability_available" | "has_capability" | "capability_available" => {
            Some(CapVal::single(cap, true))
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
        Expr::MethodCall(mc) if mc.method == "id" && mc.args.is_empty() => {
            extract_cap_ref(&mc.receiver)
        }
        Expr::Lit(el) => match &el.lit {
            Lit::Str(ls) => Some(CapRef::Wire(ls.value())),
            _ => None,
        },
        _ => None,
    }
}

fn parse_matches_macro(tokens: &proc_macro2::TokenStream) -> Option<(Expr, Pat)> {
    syn::parse::Parser::parse2(
        |input: syn::parse::ParseStream<'_>| {
            let expr: Expr = input.parse()?;
            let _: Comma = input.parse()?;
            let pat = Pat::parse_multi(input)?;
            if input.peek(Comma) {
                let _: Comma = input.parse()?;
            }
            if !input.is_empty() {
                return Err(input.error("unexpected tokens in matches!"));
            }
            Ok((expr, pat))
        },
        tokens.clone(),
    )
    .ok()
}

fn pat_avail(pat: &Pat) -> bool {
    match pat {
        Pat::Paren(p) => pat_avail(&p.pat),
        Pat::Reference(r) => pat_avail(&r.pat),
        Pat::Path(p) => last_ident(&p.path).is_some_and(|s| s == "Available"),
        Pat::Ident(pi) => {
            pi.by_ref.is_none()
                && pi.mutability.is_none()
                && ((pi.subpat.is_none() && pi.ident == "Available")
                    || pi.subpat.as_ref().is_some_and(|(_, p)| pat_avail(p)))
        }
        Pat::TupleStruct(pts) if last_ident(&pts.path).as_deref() == Some("Some") => {
            pts.elems.len() == 1 && pts.elems.first().is_some_and(pat_avail)
        }
        Pat::Or(po) => !po.cases.is_empty() && po.cases.iter().all(pat_avail),
        _ => false,
    }
}

fn pat_field_irrefutable(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) | Pat::Rest(_) => true,
        Pat::Paren(p) => pat_field_irrefutable(&p.pat),
        Pat::Reference(r) => pat_field_irrefutable(&r.pat),
        Pat::Ident(pi) => match &pi.subpat {
            None => pi
                .ident
                .to_string()
                .chars()
                .next()
                .is_some_and(|c| c == '_' || c.is_ascii_lowercase()),
            Some((_, p)) => pat_field_irrefutable(p),
        },
        _ => false,
    }
}

fn pat_unavail(pat: &Pat) -> bool {
    match pat {
        Pat::Paren(p) => pat_unavail(&p.pat),
        Pat::Reference(r) => pat_unavail(&r.pat),
        Pat::Path(p) => last_ident(&p.path).is_some_and(|s| s == "Unavailable"),
        Pat::Ident(pi) => {
            pi.by_ref.is_none()
                && pi.mutability.is_none()
                && ((pi.subpat.is_none() && pi.ident == "Unavailable")
                    || pi.subpat.as_ref().is_some_and(|(_, p)| pat_unavail(p)))
        }
        Pat::Struct(ps) if last_ident(&ps.path).as_deref() == Some("Unavailable") => {
            ps.fields.iter().all(|f| pat_field_irrefutable(&f.pat))
        }
        Pat::TupleStruct(pts) if last_ident(&pts.path).as_deref() == Some("Unavailable") => {
            pts.elems.iter().all(pat_field_irrefutable)
        }
        Pat::Or(po) => !po.cases.is_empty() && po.cases.iter().all(pat_unavail),
        _ => false,
    }
}

fn is_ignored_rust(name: &str) -> bool {
    "new|clone|copied|into|from|ok|err|unwrap_or|map|and_then|filter|collect|len|is_empty|iter|push|extend|child|children|when|when_some|on_click|on_mouse_down|on_action|disabled|enabled|listener|arc|Arc|Some|None|Ok|Err".split('|').any(|s| s == name)
}
