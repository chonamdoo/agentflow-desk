use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, Block, Expr, ExprCall, ExprField, ExprGroup, ExprMethodCall, ExprParen,
    ExprReference, FieldValue, File, GenericArgument, Ident, ImplItem, Item, Lit, Local, Macro,
    Member, Pat, PatPath, PatReference, PatTuple, PatType, Path, PathArguments, PathSegment,
    ReturnType, Stmt, TraitItem, Type, TypeGroup, TypeParen, TypeReference, UseTree,
};

use super::AgyCheckMode::*;
use super::patterns::*;
use super::{AgyCheckMode, Emitter, has_cfg_test, in_words, is_forbidden_kc_ident};

const R: usize = 0;
const W: usize = 1;
const P: usize = 2;
const D: usize = 3;
const C: usize = 4;
const WR: usize = 5;
const AR: usize = 6;

fn ln(s: Span) -> usize {
    s.start().line.max(1)
}
fn ln_at(st: usize, t: &str, off: usize) -> usize {
    st + t[..off.min(t.len())].matches('\n').count()
}
fn segs(p: &Path) -> Vec<String> {
    p.segments.iter().map(|s| s.ident.to_string()).collect()
}
fn ok_launch(p: &str) -> bool {
    p == PROVIDERS_AGY_PATH || p == AGY_ACP_PATH
}
fn ok_sub(p: &str) -> bool {
    ok_launch(p) || p == AGY_USAGE_PROBE_PATH || p == AGY_MODEL_DISCOVERY_PATH
}
fn has_agy_token(raw: &str) -> bool {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let bytes = raw.as_bytes();
    for (i, ch) in raw.char_indices() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let split_camel = !cur.is_empty()
            && ch.is_ascii_uppercase()
            && (raw[..i]
                .chars()
                .last()
                .is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
                || bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase));
        if split_camel {
            tokens.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
        .iter()
        .any(|t| matches!(t.as_str(), "agy" | "antigravity" | "cloudcode"))
        || tokens.windows(2).any(|w| w[0] == "cloud" && w[1] == "code")
}
fn is_agy_path(path: &str) -> bool {
    ok_sub(path) || path == AGY_ACCOUNT_PATH || has_agy_token(path)
}
fn path_has_agy(p: &Path) -> bool {
    p.segments
        .iter()
        .any(|s| has_agy_token(&s.ident.to_string()))
}
fn ty_has_agy(ty: &Type) -> bool {
    match unwrap_ty(ty) {
        Type::Path(p) => {
            path_has_agy(&p.path)
                || p.path.segments.iter().any(|s| {
                    if let PathArguments::AngleBracketed(ab) = &s.arguments {
                        ab.args
                            .iter()
                            .any(|a| matches!(a, GenericArgument::Type(t) if ty_has_agy(t)))
                    } else {
                        false
                    }
                })
        }
        Type::Tuple(t) => t.elems.iter().any(ty_has_agy),
        Type::Slice(s) => ty_has_agy(&s.elem),
        Type::Array(a) => ty_has_agy(&a.elem),
        _ => false,
    }
}
fn pat_has_agy(pat: &Pat) -> bool {
    match pat {
        Pat::Ident(pi) => {
            has_agy_token(&pi.ident.to_string())
                || pi.subpat.as_ref().is_some_and(|(_, s)| pat_has_agy(s))
        }
        Pat::Path(pp) => path_has_agy(&pp.path),
        Pat::TupleStruct(pt) => path_has_agy(&pt.path) || pt.elems.iter().any(pat_has_agy),
        Pat::Struct(ps) => path_has_agy(&ps.path) || ps.fields.iter().any(|f| pat_has_agy(&f.pat)),
        Pat::Tuple(pt) => pt.elems.iter().any(pat_has_agy),
        Pat::Or(po) => po.cases.iter().any(pat_has_agy),
        Pat::Slice(ps) => ps.elems.iter().any(pat_has_agy),
        Pat::Type(pt) => pat_has_agy(&pt.pat) || ty_has_agy(&pt.ty),
        Pat::Reference(pr) => pat_has_agy(&pr.pat),
        Pat::Paren(pp) => pat_has_agy(&pp.pat),
        _ => false,
    }
}
fn is_single_clean_google_url(low: &str) -> bool {
    !low.contains(char::is_whitespace) && low.matches(GOOGLEAPIS_HOST).count() == 1
}
fn is_url_prefix(low: &str, base: &str) -> bool {
    low == base
        || low
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('?'))
}
fn is_gmail_scope(low: &str) -> bool {
    low.strip_prefix(GMAIL_OAUTH_SCOPE_PREFIX).is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    })
}
fn bin_base(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    let b = low.rsplit(['/', '\\']).next().unwrap_or(&low);
    b.strip_suffix(".exe").unwrap_or(b).to_string()
}
fn unwrap_e(mut e: &Expr) -> &Expr {
    while let Expr::Group(ExprGroup { expr, .. })
    | Expr::Paren(ExprParen { expr, .. })
    | Expr::Reference(ExprReference { expr, .. }) = e
    {
        e = expr;
    }
    e
}
fn unwrap_ty(mut ty: &Type) -> &Type {
    while let Type::Group(TypeGroup { elem, .. })
    | Type::Paren(TypeParen { elem, .. })
    | Type::Reference(TypeReference { elem, .. }) = ty
    {
        ty = elem;
    }
    ty
}
fn type_has_path(ty: &Type) -> bool {
    match unwrap_ty(ty) {
        Type::Path(p) => p.path.segments.last().is_some_and(|s| {
            let id = s.ident.to_string();
            if in_words("PathBuf Path OsString String str AgyResolvedEnv", &id) {
                return true;
            }
            if let PathArguments::AngleBracketed(ab) = &s.arguments {
                for a in &ab.args {
                    if let GenericArgument::Type(t) = a {
                        if type_has_path(t) {
                            return true;
                        }
                        if id == "Result" {
                            return false;
                        }
                    }
                }
            }
            false
        }),
        Type::Tuple(t) => t.elems.iter().any(type_has_path),
        Type::Slice(s) => type_has_path(&s.elem),
        Type::Array(a) => type_has_path(&a.elem),
        _ => false,
    }
}
fn lit_str(lit: &Lit) -> Option<(String, usize)> {
    match lit {
        Lit::Str(s) => Some((s.value(), ln(s.span()))),
        Lit::ByteStr(b) => Some((
            String::from_utf8_lossy(&b.value()).into_owned(),
            ln(b.span()),
        )),
        Lit::CStr(c) => Some((c.value().to_string_lossy().into_owned(), ln(c.span()))),
        _ => None,
    }
}
fn mac_exprs(mac: &Macro) -> Option<Vec<Expr>> {
    let p = Punctuated::<Expr, syn::Token![,]>::parse_terminated;
    Some(p.parse2(mac.tokens.clone()).ok()?.into_iter().collect())
}
fn is_concat_path(p: &Path) -> bool {
    let s = segs(p);
    s == ["concat"] || s == ["std", "concat"] || s == ["core", "concat"]
}
fn concat_elem(e: &Expr) -> Option<(String, usize)> {
    match unwrap_e(e) {
        Expr::Lit(l) => match &l.lit {
            Lit::Char(c) => Some((c.value().to_string(), ln(c.span()))),
            Lit::Int(i) => Some((i.base10_digits().to_string(), ln(i.span()))),
            Lit::Bool(b) => Some((b.value.to_string(), ln(b.span()))),
            _ => lit_str(&l.lit),
        },
        Expr::Macro(m) => eval_concat(&m.mac),
        _ => None,
    }
}
fn eval_concat(mac: &Macro) -> Option<(String, usize)> {
    if !is_concat_path(&mac.path) {
        return None;
    }
    let (mut out, mut line) = (String::new(), None);
    for e in &mac_exprs(mac)? {
        let (s, l) = concat_elem(e)?;
        line.get_or_insert(l);
        out.push_str(&s);
    }
    Some((out, line.unwrap_or_else(|| ln(mac.span()))))
}
fn expr_str(e: &Expr) -> Option<(String, usize)> {
    match unwrap_e(e) {
        Expr::Lit(l) => lit_str(&l.lit),
        Expr::Macro(m) => eval_concat(&m.mac),
        _ => None,
    }
}
fn expr_id(e: &Expr) -> Option<String> {
    match unwrap_e(e) {
        Expr::Path(p) if p.qself.is_none() && p.path.segments.len() == 1 => {
            Some(p.path.segments[0].ident.to_string())
        }
        _ => None,
    }
}
fn find_bnd(h: &str, ndl: &str, bef: fn(u8) -> bool, aft: fn(u8) -> bool) -> Option<usize> {
    let b = h.as_bytes();
    h.match_indices(ndl).find_map(|(s, _)| {
        let e = s + ndl.len();
        ((s == 0 || bef(b[s - 1])) && (e == b.len() || aft(b[e]))).then_some(s)
    })
}
fn is_agy_shell(s: &str) -> bool {
    let sep = |c: char| c.is_ascii_whitespace() || matches!(c, ';' | '&' | '|');
    s.contains(sep)
        && s.to_ascii_lowercase()
            .split(sep)
            .any(|w| matches!(w.rsplit(['/', '\\']).next().unwrap_or(w), "agy" | "agy.exe"))
}
fn is_agy_cred(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    let nb: fn(u8) -> bool = |c| !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
    l == "agy_home"
        || l.contains("antigravity-cli")
        || l == ".agy"
        || [".gemini", ".config/agy", ".config\\agy"]
            .iter()
            .any(|t| find_bnd(&l, t, |_| true, nb).is_some())
        || find_bnd(&l, ".agy", |c| matches!(c, b'/' | b'\\' | b' ' | b'\t'), nb).is_some()
}
fn kc_shell_off(s: &str) -> Option<usize> {
    let low = s.to_ascii_lowercase();
    for (bin, subs) in [
        ("security", "find- dump- export show-keychain"),
        ("secret-tool", "lookup search store"),
    ] {
        if let Some(i) = low.match_indices(bin).find_map(|(i, _)| {
            let a = &low[i + bin.len()..];
            (a.starts_with(char::is_whitespace)
                && subs.split(' ').any(|x| a.trim_start().starts_with(x)))
            .then_some(i)
        }) {
            return Some(i);
        }
    }
    None
}
fn pat_ends(p: &Pat, suf: &[&str]) -> bool {
    matches!(p, Pat::Path(PatPath { path, .. }) if { let s = segs(path); s.len() >= suf.len() && s[s.len() - suf.len()..].iter().zip(suf).all(|(a, b)| a == b) })
}

#[derive(Default)]
struct Imports {
    aliases: BTreeMap<String, &'static str>,
    fs_wild: bool,
    agy_consts: BTreeSet<String>,
    const_strs: BTreeMap<String, String>,
    kc_uses: Vec<usize>,
}
struct ImpChain<'a> {
    base: &'a Imports,
    frames: &'a [Imports],
}
impl<'a> ImpChain<'a> {
    fn iter(&self) -> impl Iterator<Item = &Imports> {
        self.frames.iter().rev().chain(std::iter::once(self.base))
    }
    fn alias(&self, name: &str) -> Option<&'static str> {
        self.iter().find_map(|i| i.aliases.get(name).copied())
    }
    fn fs_wild(&self) -> bool {
        self.iter().any(|i| i.fs_wild)
    }
    fn has_agy_const(&self, name: &str) -> bool {
        self.iter().any(|i| i.agy_consts.contains(name))
    }
    fn const_str(&self, name: &str) -> Option<&str> {
        self.iter()
            .find_map(|i| i.const_strs.get(name).map(String::as_str))
    }
}
fn is_fs_pfx(p: &[String]) -> bool {
    matches!(p, [a] if a == "fs")
        || matches!(p, [a, b] if matches!(a.as_str(), "std" | "tokio" | "unix" | "windows") && b == "fs")
        || matches!(p, [a, b, c, d] if a == "std" && b == "os" && matches!(c.as_str(), "unix" | "windows") && d == "fs")
}
fn fs_op(n: &str) -> Option<&'static str> {
    if in_words(FS_READ_NAMES, n) {
        Some("read")
    } else if in_words(FS_WRITE_NAMES, n) {
        Some("write")
    } else if in_words(FS_PROBE_NAMES, n) {
        Some("probe")
    } else {
        None
    }
}
fn walk_use(
    path: &str,
    pfx: &mut Vec<String>,
    t: &UseTree,
    line: usize,
    base: &ImpChain<'_>,
    out: &mut Imports,
) {
    let has_alias = |out: &Imports, k: &str, tag: &str| {
        out.aliases.get(k) == Some(&tag) || base.alias(k) == Some(tag)
    };
    let is_tt = |out: &Imports, x: &str| x == "TurnTransport" || has_alias(out, x, "tt");
    let is_fs =
        |out: &Imports, p: &[String]| is_fs_pfx(p) || (p.len() == 1 && has_alias(out, &p[0], "fs"));
    let reg = |orig: &str, alias: &str, out: &mut Imports| {
        if pfx.is_empty() && is_forbidden_kc_ident(path, orig) {
            out.kc_uses.push(line);
        }
        if orig == "TurnTransport" || (orig == "self" && pfx.last().is_some_and(|x| is_tt(out, x)))
        {
            out.aliases.insert(alias.into(), "tt");
        }
        if orig == "AcpSession" && pfx.last().is_some_and(|x| is_tt(out, x)) {
            out.aliases.insert(alias.into(), "acp");
        }
        if matches!(orig, "Command" | "CommandBuilder") && alias != orig {
            out.aliases.insert(alias.into(), "cmd");
        }
        if orig.contains("AGY") && (alias != orig || orig.contains("BIN")) {
            out.agy_consts.insert(alias.into());
        }
        if orig == "fs" && alias != "fs" && is_fs_pfx(&[pfx.as_slice(), &["fs".into()]].concat()) {
            out.aliases.insert(alias.into(), "fs");
        }
        if is_fs(out, pfx)
            && let Some(tag) = match orig {
                "self" if alias != "self" => Some("fs"),
                "File" => Some("file"),
                "OpenOptions" => Some("oo"),
                _ => fs_op(orig),
            }
        {
            out.aliases.insert(alias.into(), tag);
        }
    };
    match t {
        UseTree::Path(p) => {
            let s = p.ident.to_string();
            if pfx.is_empty() && is_forbidden_kc_ident(path, &s) {
                out.kc_uses.push(line);
            }
            pfx.push(s);
            walk_use(path, pfx, &p.tree, line, base, out);
            pfx.pop();
        }
        UseTree::Group(g) => g
            .items
            .iter()
            .for_each(|i| walk_use(path, pfx, i, line, base, out)),
        UseTree::Glob(_) => {
            if is_fs(out, pfx) {
                out.fs_wild = true;
            }
            if pfx.last().is_some_and(|x| is_tt(out, x)) {
                out.aliases.insert("AcpSession".into(), "acp");
            }
        }
        UseTree::Name(n) => reg(&n.ident.to_string(), &n.ident.to_string(), out),
        UseTree::Rename(r) => reg(&r.ident.to_string(), &r.rename.to_string(), out),
    }
}
fn is_cmd_new(s: &[String], imp: &ImpChain<'_>) -> bool {
    s.len() >= 2
        && s.last().map(String::as_str) == Some("new")
        && (matches!(s[s.len() - 2].as_str(), "Command" | "CommandBuilder")
            || imp.alias(&s[s.len() - 2]) == Some("cmd"))
}
fn spawn_arg<'a>(call: &'a ExprCall, imp: &ImpChain<'_>) -> Option<Option<&'a Expr>> {
    let Expr::Path(p) = call.func.as_ref() else {
        return None;
    };
    let s = segs(&p.path);
    (is_cmd_new(&s, imp)
        || s.last()
            .is_some_and(|x| in_words("posix_spawn execvp execve execv", x)))
    .then(|| call.args.first())
}
fn spawn_root(mut e: &Expr, imp: &ImpChain<'_>, skip_arg: bool) -> (bool, Option<String>) {
    loop {
        e = unwrap_e(e);
        match e {
            Expr::MethodCall(mc)
                if !skip_arg || !matches!(mc.method.to_string().as_str(), "arg" | "args") =>
            {
                e = &mc.receiver
            }
            Expr::Call(c) => return (spawn_arg(c, imp).is_some(), None),
            _ => return (false, expr_id(e)),
        }
    }
}
fn classify_fs(s: &[String], imp: &ImpChain<'_>) -> Option<&'static str> {
    let last = s.last()?.as_str();
    let prev = (s.len() >= 2).then(|| s[s.len() - 2].as_str());
    if s.iter().any(|x| x == "fs_extra") {
        return Some("read");
    }
    match (prev, prev.and_then(|p| imp.alias(p)), last) {
        (Some("WalkDir" | "OpenOptions"), _, "new")
        | (Some("glob"), _, "glob")
        | (Some("Connection"), _, "open")
        | (Some("File"), _, "open" | "options")
        | (_, Some("file"), "open" | "options")
        | (_, Some("oo"), "new") => Some("read"),
        (Some("File"), _, "create" | "create_new") | (_, Some("file"), "create" | "create_new") => {
            Some("write")
        }
        (Some("fs"), _, _) | (_, Some("fs"), _) => fs_op(last),
        (None, _, _) => imp
            .alias(last)
            .filter(|k| matches!(*k, "read" | "write" | "probe"))
            .or_else(|| imp.fs_wild().then(|| fs_op(last)).flatten()),
        _ => None,
    }
}
fn collect_ts(
    tokens: TokenStream,
    strs: &mut Vec<(String, usize)>,
    ids: &mut Vec<(String, usize)>,
) {
    for tt in tokens {
        match tt {
            TokenTree::Group(g) => collect_ts(g.stream(), strs, ids),
            TokenTree::Ident(id) => ids.push((id.to_string(), ln(id.span()))),
            TokenTree::Literal(lit) => {
                if let Ok(p) = syn::parse_str::<Lit>(&lit.to_string())
                    && let Some((v, _)) = lit_str(&p)
                {
                    strs.push((v, ln(lit.span())));
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Facts {
    strs: Vec<(String, usize)>,
    ids: Vec<String>,
    calls: Vec<Vec<String>>,
    methods: Vec<(String, Option<String>)>,
    fields: Vec<String>,
}
impl<'ast> Visit<'ast> for Facts {
    fn visit_lit(&mut self, l: &'ast Lit) {
        if let Some(p) = lit_str(l) {
            self.strs.push(p);
        }
    }
    fn visit_path_segment(&mut self, s: &'ast PathSegment) {
        self.ids.push(s.ident.to_string());
        visit::visit_path_segment(self, s);
    }
    fn visit_expr(&mut self, e: &'ast Expr) {
        match e {
            Expr::Field(ExprField {
                member: Member::Named(id),
                ..
            }) => self.fields.push(id.to_string()),
            Expr::Call(c) => {
                if let Expr::Path(p) = c.func.as_ref() {
                    self.calls.push(segs(&p.path));
                }
            }
            Expr::MethodCall(c) => self.methods.push((
                c.method.to_string(),
                c.args.first().and_then(expr_str).map(|x| x.0),
            )),
            Expr::Macro(m) => {
                if let Some(p) = eval_concat(&m.mac) {
                    self.strs.push(p);
                } else if let Some(es) = mac_exprs(&m.mac) {
                    es.iter().for_each(|x| self.visit_expr(x));
                } else if let Ok(ss) = Block::parse_within.parse2(m.mac.tokens.clone()) {
                    ss.iter().for_each(|s| self.visit_stmt(s));
                } else {
                    let mut ids = Vec::new();
                    collect_ts(m.mac.tokens.clone(), &mut self.strs, &mut ids);
                    self.ids.extend(ids.into_iter().map(|x| x.0));
                }
                return;
            }
            _ => {}
        }
        visit::visit_expr(self, e);
    }
}
fn scan_e(e: &Expr) -> Facts {
    let mut f = Facts::default();
    f.visit_expr(e);
    f
}
fn tainted(mode: AgyCheckMode, f: &Facts, cs: &BTreeSet<String>, fns: &BTreeSet<String>) -> bool {
    if f.ids.iter().any(|i| cs.contains(i)) {
        return true;
    }
    let j = |arg: &str| {
        f.methods
            .iter()
            .any(|(m, a)| m == "join" && a.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(arg)))
    };
    match mode {
        Fs => {
            f.strs.iter().any(|x| is_agy_cred(&x.0))
                || f.fields.iter().any(|x| x == "agy_home")
                || f.fields
                    .iter()
                    .chain(&f.ids)
                    .any(|x| x == "login_store" || x == "login_store_names")
                || f.ids.iter().any(|i| in_words(AGY_IDENT_SOURCES, i))
                || f.calls
                    .iter()
                    .any(|c| c.last().is_some_and(|l| fns.contains(l)))
                || f.methods.iter().any(|(m, _)| fns.contains(m))
                || j("profiles")
                || ((f.strs.iter().any(|x| x.0.eq_ignore_ascii_case(".config"))
                    || f.ids.iter().any(|i| i == "config_dir"))
                    && j("agy"))
        }
        Keychain => f
            .strs
            .iter()
            .any(|x| matches!(bin_base(&x.0).as_str(), "security" | "secret-tool")),
        LaunchSite => f.strs.iter().any(|x| bin_base(&x.0) == "agy"),
        Subcommand => f
            .strs
            .iter()
            .any(|x| in_words(DISALLOWED_SUBCMDS, &x.0.to_ascii_lowercase())),
        ForbiddenFlags => false,
    }
}
fn resolve_str_with<'a>(
    e: &Expr,
    lookup: impl Fn(&str) -> Option<&'a str>,
) -> Option<(String, usize)> {
    expr_str(e)
        .or_else(|| expr_id(e).and_then(|id| lookup(&id).map(|v| (v.to_string(), ln(e.span())))))
}
fn collect_top(
    path: &str,
    items: &[Item],
    skip_t: bool,
    imp: &mut Imports,
    cf: &mut Vec<(String, Facts)>,
    ce: &mut Vec<(String, Expr)>,
) {
    let push = |cf: &mut Vec<(String, Facts)>,
                ce: Option<&mut Vec<(String, Expr)>>,
                a: &[Attribute],
                id: &Ident,
                e: &Expr| {
        if !(skip_t && has_cfg_test(a)) && id != "_" {
            cf.push((id.to_string(), scan_e(e)));
            if let Some(ce) = ce {
                ce.push((id.to_string(), e.clone()));
            }
        }
    };
    for item in items {
        match item {
            Item::Mod(m) if !(skip_t && has_cfg_test(&m.attrs)) => {
                if let Some((_, sub)) = &m.content {
                    collect_top(path, sub, skip_t, imp, cf, ce);
                }
            }
            Item::Impl(im) if !(skip_t && has_cfg_test(&im.attrs)) => {
                for ii in &im.items {
                    if let ImplItem::Const(c) = ii {
                        push(cf, Some(ce), &c.attrs, &c.ident, &c.expr);
                    }
                }
            }
            Item::Trait(tr) if !(skip_t && has_cfg_test(&tr.attrs)) => {
                for ti in &tr.items {
                    if let TraitItem::Const(c) = ti
                        && let Some((_, e)) = &c.default
                    {
                        push(cf, Some(ce), &c.attrs, &c.ident, e);
                    }
                }
            }
            Item::Use(u) if !(skip_t && has_cfg_test(&u.attrs)) => {
                let mut cur = Imports::default();
                let chain = ImpChain {
                    base: imp,
                    frames: &[],
                };
                walk_use(
                    path,
                    &mut Vec::new(),
                    &u.tree,
                    ln(u.use_token.span),
                    &chain,
                    &mut cur,
                );
                imp.aliases.extend(cur.aliases);
                imp.fs_wild |= cur.fs_wild;
                imp.agy_consts.extend(cur.agy_consts);
                imp.kc_uses.extend(cur.kc_uses);
            }
            Item::ExternCrate(ec) if !(skip_t && has_cfg_test(&ec.attrs)) => {
                if is_forbidden_kc_ident(path, &ec.ident.to_string()) {
                    imp.kc_uses.push(ln(ec.extern_token.span));
                }
            }
            Item::Const(c) => push(cf, Some(ce), &c.attrs, &c.ident, &c.expr),
            Item::Static(s) => push(cf, None, &s.attrs, &s.ident, &s.expr),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Scope {
    name: String,
    in_test: bool,
    ret_path: bool,
    emitted: bool,
    tainted_const: bool,
    sinks: [Option<usize>; 7],
    pending: BTreeSet<String>,
    facts: Facts,
}

pub(crate) fn check_rust_file(mode: AgyCheckMode, path: &str, file: &File, em: &mut Emitter) {
    let skip_t = mode != Fs && mode != Keychain;
    let (mut imp, mut cf, mut ce) = (Imports::default(), Vec::new(), Vec::new());
    collect_top(path, &file.items, skip_t, &mut imp, &mut cf, &mut ce);
    if mode == Keychain {
        imp.kc_uses
            .iter()
            .for_each(|&l| em.emit(path, l, MSG_KC_API));
    }
    let mut consts = if mode == LaunchSite {
        imp.agy_consts.clone()
    } else {
        BTreeSet::new()
    };
    if mode != ForbiddenFlags {
        let empty = BTreeSet::new();
        while {
            let b = consts.len();
            for (n, f) in &cf {
                if !consts.contains(n) && tainted(mode, f, &consts, &empty) {
                    consts.insert(n.clone());
                }
            }
            consts.len() > b
        } {}
    }
    while {
        let b = imp.const_strs.len();
        for (n, e) in &ce {
            if !imp.const_strs.contains_key(n)
                && let Some((v, _)) =
                    resolve_str_with(e, |id| imp.const_strs.get(id).map(String::as_str))
            {
                imp.const_strs.insert(n.clone(), v);
            }
        }
        imp.const_strs.len() > b
    } {}
    let mut w = Walker {
        mode,
        path,
        imp: &imp,
        consts: &consts,
        em,
        test_d: 0,
        claude_d: 0,
        agy_d: 0,
        field: None,
        block_imps: Vec::new(),
        scopes: Vec::new(),
        done: Vec::new(),
    };
    w.visit_file(file);
    let mut path_fns = BTreeSet::new();
    if mode == Fs {
        while {
            let b = path_fns.len();
            for f in &w.done {
                if !f.in_test
                    && f.ret_path
                    && !path_fns.contains(&f.name)
                    && (f.tainted_const || tainted(mode, &f.facts, &consts, &path_fns))
                {
                    path_fns.insert(f.name.clone());
                }
            }
            path_fns.len() > b
        } {}
    }
    let nb: fn(u8) -> bool = |b| !b.is_ascii_alphanumeric() && b != b'_';
    let ws: fn(u8) -> bool = |b| b.is_ascii_whitespace();
    for s in w.done {
        let t = s.tainted_const || tainted(mode, &s.facts, &consts, &path_fns);
        let mut emit = |l: Option<usize>, m: &str| {
            if let Some(ln) = l {
                em.emit(path, ln, m);
            }
        };
        match mode {
            Fs if t => {
                let sfs = s.facts.strs.iter().any(|x| {
                    let l = x.0.to_ascii_lowercase();
                    SHELL_FS_CMDS
                        .split(' ')
                        .any(|c| find_bnd(&l, c, nb, ws).is_some_and(|o| o + c.len() < l.len()))
                });
                let td = s.facts.strs.iter().any(|x| x.0.starts_with("/tmp/"))
                    || s.facts.ids.iter().any(|x| in_words(TEMPDIR_IDENTS, x))
                    || s.facts
                        .methods
                        .iter()
                        .any(|x| in_words(TEMPDIR_IDENTS, &x.0));
                if s.sinks[R].is_some() {
                    emit(s.sinks[R], MSG_FS_READ);
                } else if sfs {
                    emit(s.sinks[C], MSG_FS_CHILD);
                }
                let wm = if s.in_test {
                    MSG_FS_TEST_WRITE
                } else {
                    MSG_FS_WRITE
                };
                emit(s.sinks[W].filter(|_| !s.in_test || !td), wm);
                if !s.in_test {
                    let ap = path == AGY_ACCOUNT_PATH && s.name == "is_agy_dir_initialized";
                    let ad =
                        ap || (path == AGY_ACCOUNT_PATH && s.name == "resolve_agy_account_env");
                    emit(s.sinks[P].filter(|_| !ap), MSG_FS_PROBE);
                    emit(s.sinks[D].filter(|_| !ad), MSG_FS_DIR);
                }
            }
            Keychain if !s.emitted && t => emit(s.sinks[C], MSG_KC_FN),
            LaunchSite if !s.emitted && !ok_launch(path) => {
                if s.facts.strs.iter().any(|x| is_agy_shell(&x.0)) && s.sinks[C].is_some() {
                    emit(s.sinks[C], MSG_LAUNCH_STR);
                } else if t {
                    emit(s.sinks[WR], MSG_LAUNCH);
                }
            }
            Subcommand if ok_sub(path) && !s.emitted && t => emit(s.sinks[AR], MSG_SUBCMD_VAR),
            _ => {}
        }
    }
}

struct Walker<'a> {
    mode: AgyCheckMode,
    path: &'a str,
    imp: &'a Imports,
    consts: &'a BTreeSet<String>,
    em: &'a mut Emitter,
    test_d: usize,
    claude_d: usize,
    agy_d: usize,
    field: Option<String>,
    block_imps: Vec<Imports>,
    scopes: Vec<Scope>,
    done: Vec<Scope>,
}

impl Walker<'_> {
    fn is_allowed_google_api(&self, low: &str, original: &str) -> bool {
        if is_agy_path(self.path) || self.agy_d > 0 || !is_single_clean_google_url(low) {
            return false;
        }
        match self.path {
            SMALLS_PATH => is_url_prefix(low, GEMINI_IMAGE_BASE_URL),
            MOBILE_PARITY_PATH => {
                low == FCM_OAUTH_SCOPE
                    || low == GOOGLE_OAUTH_TOKEN_URL
                    || is_url_prefix(low, FCM_SEND_BASE_URL)
            }
            PERSONAL_CALENDAR_PATH => matches!(
                original,
                CALENDAR_SCOPE | CALENDAR_WRITE_SCOPE | CALENDAR_FREEBUSY | CALENDAR_API_BASE
            ),
            PERSONAL_OAUTH_PATH => matches!(original, PERSONAL_USERINFO_URL | PERSONAL_REVOKE_URL),
            CONNECTORS_RUNTIME_PATH => {
                is_url_prefix(low, GMAIL_API_BASE_URL)
                    || low == GOOGLE_OAUTH_TOKEN_URL
                    || is_gmail_scope(low)
            }
            DIRECT_API_BINDING_PATH => low == GOOGLE_DIRECT_API_HOST,
            _ => false,
        }
    }
    fn imp_chain(&self) -> ImpChain<'_> {
        ImpChain {
            base: self.imp,
            frames: &self.block_imps,
        }
    }
    fn has_const(&self, id: &str) -> bool {
        self.consts.contains(id) || self.imp_chain().has_agy_const(id)
    }
    fn push_block_frame(&mut self, items: Vec<&Item>) {
        self.block_imps.push(Imports::default());
        let mut kc = Vec::new();
        for item in items {
            match item {
                Item::Use(u) if !self.skip(&u.attrs) => {
                    let mut cur = Imports::default();
                    let chain = self.imp_chain();
                    walk_use(
                        self.path,
                        &mut Vec::new(),
                        &u.tree,
                        ln(u.use_token.span),
                        &chain,
                        &mut cur,
                    );
                    kc.extend(cur.kc_uses.iter().copied());
                    if let Some(top) = self.block_imps.last_mut() {
                        top.aliases.extend(cur.aliases);
                        top.fs_wild |= cur.fs_wild;
                        top.agy_consts.extend(cur.agy_consts);
                        top.kc_uses.extend(cur.kc_uses);
                    }
                }
                Item::ExternCrate(ec) if !self.skip(&ec.attrs) => {
                    if is_forbidden_kc_ident(self.path, &ec.ident.to_string()) {
                        let line = ln(ec.extern_token.span);
                        kc.push(line);
                        if let Some(top) = self.block_imps.last_mut() {
                            top.kc_uses.push(line);
                        }
                    }
                }
                Item::Const(c) if !self.skip(&c.attrs) && c.ident != "_" => {
                    let name = c.ident.to_string();
                    let val = {
                        let chain = self.imp_chain();
                        resolve_str_with(&c.expr, |id| chain.const_str(id)).map(|(v, _)| v)
                    };
                    let f = scan_e(&c.expr);
                    let is_tainted = self.mode != ForbiddenFlags
                        && (tainted(self.mode, &f, self.consts, &BTreeSet::new())
                            || f.ids.iter().any(|i| self.has_const(i)));
                    if let Some(top) = self.block_imps.last_mut() {
                        if let Some(v) = val {
                            top.const_strs.insert(name.clone(), v);
                        }
                        if is_tainted {
                            top.agy_consts.insert(name);
                        }
                    }
                }
                _ => {}
            }
        }
        if self.mode == Keychain {
            for l in kc {
                self.emit(l, MSG_KC_API);
            }
        }
    }
    fn emit(&mut self, l: usize, m: &str) {
        self.em.emit(self.path, l, m);
    }
    fn emit_mark(&mut self, l: usize, m: &str) {
        self.emit(l, m);
        if let Some(s) = self.scopes.last_mut() {
            s.emitted = true;
        }
    }
    fn skip(&self, a: &[Attribute]) -> bool {
        self.mode != Fs && self.mode != Keychain && has_cfg_test(a)
    }
    fn mark(&mut self, i: usize, l: usize) {
        if let Some(s) = self.scopes.last_mut() {
            s.sinks[i].get_or_insert(l);
        }
    }
    fn with_td(&mut self, a: &[Attribute], f: impl FnOnce(&mut Self)) {
        if self.skip(a) {
            return;
        }
        let t = usize::from(self.mode == Fs && has_cfg_test(a));
        self.test_d += t;
        f(self);
        self.test_d -= t;
    }
    fn enter_fn(&mut self, sig: &syn::Signature, a: &[Attribute], b: &Block) {
        self.with_td(a, |w| {
            let name = sig.ident.to_string();
            let agy = has_agy_token(&name);
            let ret_path = w.mode == Fs
                && !(w.path == AGY_ACCOUNT_PATH && name == "is_agy_dir_initialized")
                && matches!(&sig.output, ReturnType::Type(_, ty) if type_has_path(ty));
            w.scopes.push(Scope {
                name,
                in_test: w.test_d > 0,
                ret_path,
                ..Scope::default()
            });
            w.agy_d += usize::from(agy);
            w.visit_block(b);
            w.agy_d -= usize::from(agy);
            if let Some(s) = w.scopes.pop() {
                w.done.push(s);
            }
        });
    }
    fn handle_str(&mut self, val: &str, line: usize) {
        let low = val.to_ascii_lowercase();
        if !(self.mode == Subcommand
            && matches!(self.field.as_deref(), Some("login_args" | "login_command")))
            && let Some(s) = self.scopes.last_mut()
        {
            s.facts.strs.push((val.into(), line));
        }
        match self.mode {
            Keychain => {
                if in_words(KEYCHAIN_SUBCMDS, &low) {
                    self.emit(line, MSG_KC_API);
                }
                if let Some(off) = kc_shell_off(val) {
                    self.emit_mark(ln_at(line, val, off), MSG_KC_CLI);
                }
            }
            Subcommand => {
                if let Some(p) = low.find(GOOGLEAPIS_HOST)
                    && !self.is_allowed_google_api(&low, val)
                {
                    self.emit(ln_at(line, val, p), MSG_GOOGLEAPI);
                }
                let f = self.field.as_deref();
                let hint = self.path == PROVIDERS_AGY_PATH
                    && ((f == Some("command") && low == INSTALL_HINT_CMD)
                        || (f == Some("docs_url") && low == INSTALL_HINT_DOCS));
                if !hint
                    && let Some(p) = low.find(ANTIGRAVITY_HOST)
                    && (low.contains("https://") || low.contains("http://"))
                {
                    self.emit(ln_at(line, val, p), MSG_ANTIGRAVITY);
                }
            }
            ForbiddenFlags => {
                let nb: fn(u8) -> bool = |c| !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
                if let Some(off) = ALWAYS_FORBIDDEN_FLAGS
                    .split(' ')
                    .find_map(|f| find_bnd(val, f, nb, nb))
                {
                    self.emit(ln_at(line, val, off), MSG_FLAG);
                }
                if self.path != PROVIDERS_CLAUDE_PATH
                    && self.path != JOURNEY_FAKE_CLI_PATH
                    && self.claude_d == 0
                    && let Some(off) = find_bnd(val, DANGER_SKIP_FLAG, nb, nb)
                {
                    self.emit(ln_at(line, val, off), MSG_DANGER);
                }
            }
            _ => {}
        }
    }
    fn check_const(&mut self, name: &str, ty: &Type, expr: &Expr) {
        if self.mode != Subcommand || !ok_sub(self.path) {
            return;
        }
        let elem = match unwrap_ty(ty) {
            Type::Array(a) => &a.elem,
            Type::Slice(s) => &s.elem,
            _ => return,
        };
        if !matches!(unwrap_ty(elem), Type::Path(p) if p.path.is_ident("str")) {
            return;
        }
        let Expr::Array(arr) = unwrap_e(expr) else {
            return;
        };
        let resolved: Vec<_> = {
            let imp = self.imp_chain();
            arr.elems
                .iter()
                .map(|el| {
                    let s = resolve_str_with(el, |id| imp.const_str(id));
                    let tainted_id = expr_id(el)
                        .is_some_and(|id| self.consts.contains(&id) || imp.has_agy_const(&id));
                    (s, ln(el.span()), tainted_id)
                })
                .collect()
        };
        if resolved.is_empty() {
            if name == "AGY_ACP_ARGS" {
                self.emit(ln(arr.span()), MSG_ACP_ARGS);
            } else if name.starts_with("AGY_") && name.ends_with("_ARGS") {
                self.emit(ln(arr.span()), MSG_CONST_SUBCMD);
            }
            return;
        }
        if let Some((first, fln, _)) = resolved.first() {
            let line = first.as_ref().map_or(*fln, |x| x.1);
            if name == "AGY_ACP_ARGS" && first.as_ref().is_none_or(|(v, _)| v != "acp") {
                self.emit(line, MSG_ACP_ARGS);
            } else if name.starts_with("AGY_")
                && name.ends_with("_ARGS")
                && name != "AGY_ACP_ARGS"
                && first
                    .as_ref()
                    .is_none_or(|(v, _)| !in_words(ALLOWLISTED_SUBCMDS, v))
            {
                self.emit(line, MSG_CONST_SUBCMD);
            }
        }
        for (s, eln, tainted_id) in &resolved {
            if let Some((v, l)) = s {
                if in_words(DISALLOWED_SUBCMDS, &v.to_ascii_lowercase()) {
                    self.emit(*l, MSG_SUBCMD_CONST);
                }
            } else if *tainted_id {
                self.emit(*eln, MSG_SUBCMD_CONST);
            }
        }
    }
    fn handle_call(&mut self, call: &ExprCall) {
        let line = ln(call.func.span());
        let Expr::Path(p) = call.func.as_ref() else {
            return;
        };
        let s = segs(&p.path);
        if let Some(sc) = self.scopes.last_mut() {
            sc.facts.calls.push(s.clone());
        }
        let (fs_cls, is_cmd, sp_arg) = {
            let imp = self.imp_chain();
            (
                classify_fs(&s, &imp),
                is_cmd_new(&s, &imp),
                spawn_arg(call, &imp),
            )
        };
        match self.mode {
            Fs => {
                let in_t = self.scopes.last().is_some_and(|x| x.in_test);
                match fs_cls {
                    Some("read") => self.mark(R, line),
                    Some("write") => self.mark(W, line),
                    Some("probe") if !in_t => self.mark(P, line),
                    _ if is_cmd => {
                        self.mark(C, line);
                        if let Some((b, _)) = call.args.first().and_then(expr_str)
                            && in_words(DIRECT_CHILD_FS_BINS, &bin_base(&b))
                        {
                            self.mark(R, line);
                        }
                    }
                    _ => {}
                }
            }
            Keychain if is_cmd => {
                let kc = |a: &Expr| {
                    expr_str(a).is_some_and(|x| {
                        matches!(bin_base(&x.0).as_str(), "security" | "secret-tool")
                    }) || expr_id(a).is_some_and(|id| self.has_const(&id))
                };
                if call.args.first().is_some_and(kc) {
                    self.emit_mark(line, MSG_KC_CLI);
                } else {
                    self.mark(C, line);
                }
            }
            LaunchSite if !ok_launch(self.path) => {
                if let Some(arg) = sp_arg {
                    let agy = |a: &Expr| {
                        let tail = match unwrap_e(a) {
                            Expr::Path(p) => p.path.segments.last().map(|x| x.ident.to_string()),
                            Expr::Field(ExprField {
                                member: Member::Named(id),
                                ..
                            }) => Some(id.to_string()),
                            _ => None,
                        };
                        expr_str(a).is_some_and(|x| bin_base(&x.0) == "agy")
                            || expr_id(a).is_some_and(|id| self.has_const(&id))
                            || tail.is_some_and(|n| n.to_ascii_lowercase().contains("agy"))
                    };
                    if arg.is_some_and(agy) {
                        return self.emit_mark(line, MSG_LAUNCH);
                    }
                    self.mark(C, line);
                    if !arg.and_then(expr_str).is_some_and(|r| {
                        let b = bin_base(&r.0);
                        b != "agy" && !in_words(WRAPPER_BINS, &b)
                    }) {
                        self.mark(WR, line);
                    }
                }
            }
            _ => {}
        }
    }
    fn handle_method(&mut self, call: &ExprMethodCall) -> bool {
        let (m, line) = (call.method.to_string(), ln(call.method.span()));
        if self.mode == Fs && self.test_d > 0 && m == "insert" && safe_insert(call) {
            self.visit_expr(&call.receiver);
            return false;
        }
        if let Some(s) = self.scopes.last_mut() {
            s.facts
                .methods
                .push((m.clone(), call.args.first().and_then(expr_str).map(|x| x.0)));
        }
        let is_arg = matches!(m.as_str(), "arg" | "args");
        match self.mode {
            Fs => {
                let in_t = self.scopes.last().is_some_and(|x| x.in_test);
                let idx = match m.as_str() {
                    "read_dir" | "read_link" | "canonicalize" => Some(R),
                    "exists" | "try_exists" | "metadata" | "symlink_metadata" | "is_file"
                        if !in_t =>
                    {
                        Some(P)
                    }
                    "is_dir" if !in_t => Some(D),
                    _ => None,
                };
                if let Some(i) = idx {
                    self.mark(i, line);
                }
            }
            LaunchSite if !ok_launch(self.path) && is_arg => {
                let hit = call.args.iter().any(|a| {
                    let f = scan_e(a);
                    f.strs
                        .iter()
                        .any(|s| bin_base(&s.0) == "agy" || is_agy_shell(&s.0))
                        || f.ids.iter().any(|id| self.has_const(id))
                });
                if hit {
                    self.emit_mark(line, MSG_LAUNCH_WRAP);
                }
            }
            Subcommand if ok_sub(self.path) => {
                if is_arg {
                    let (is_sp, rid) = spawn_root(&call.receiver, &self.imp_chain(), true);
                    let pend = rid.is_some_and(|id| {
                        self.scopes
                            .last_mut()
                            .is_some_and(|s| s.pending.remove(&id))
                    });
                    let first = call.args.first().and_then(|a| {
                        expr_str(a).or_else(|| match unwrap_e(a) {
                            Expr::Array(arr) => arr.elems.first().and_then(expr_str),
                            Expr::Macro(mc) => {
                                mac_exprs(&mc.mac).and_then(|v| v.first().and_then(expr_str))
                            }
                            _ => None,
                        })
                    });
                    if (is_sp || pend)
                        && let Some((v, l)) = first
                        && !in_words(ALLOWLISTED_SUBCMDS, &v)
                    {
                        self.emit(l, MSG_SUBCMD);
                    }
                }
                if is_arg
                    || (m == "push"
                        && expr_id(&call.receiver)
                            .is_some_and(|id| id == "args" || id.ends_with("_args")))
                {
                    self.mark(AR, line);
                    for a in &call.args {
                        for (v, l) in scan_e(a).strs {
                            if in_words(DISALLOWED_SUBCMDS, &v.to_ascii_lowercase()) {
                                self.emit_mark(l, MSG_SUBCMD_ARGV);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }
    fn visit_macro(&mut self, mac: &Macro, is_item: bool) {
        if self.mode == Fs
            && self.test_d > 0
            && mac.path.is_ident("assert")
            && safe_assert(mac, &self.imp_chain())
        {
            return;
        }
        if let Some((s, l)) = eval_concat(mac) {
            self.handle_str(&s, l);
        } else if mac.path.is_ident("macro_rules") {
            for tt in mac.tokens.clone() {
                if let TokenTree::Group(g) = tt
                    && matches!(
                        g.delimiter(),
                        Delimiter::Brace | Delimiter::Parenthesis | Delimiter::Bracket
                    )
                {
                    self.scan_tokens(g.stream());
                }
            }
        } else if is_item && let Ok(f) = syn::parse2::<File>(mac.tokens.clone()) {
            self.visit_file(&f);
        } else if let Some(es) = mac_exprs(mac) {
            es.iter().for_each(|e| self.visit_expr(e));
        } else if let Ok(ss) = Block::parse_within.parse2(mac.tokens.clone()) {
            ss.iter().for_each(|s| self.visit_stmt(s));
        } else {
            self.scan_tokens(mac.tokens.clone());
        }
    }
    fn scan_tokens(&mut self, tokens: TokenStream) {
        let (mut strs, mut ids) = (Vec::new(), Vec::new());
        collect_ts(tokens, &mut strs, &mut ids);
        strs.into_iter().for_each(|(v, l)| self.handle_str(&v, l));
        for (id, l) in ids {
            if self.mode == Keychain
                && (in_words(KEYCHAIN_API_IDENTS, &id) || is_forbidden_kc_ident(self.path, &id))
            {
                self.emit(l, MSG_KC_API);
            }
            let hc = self.has_const(&id);
            if let Some(s) = self.scopes.last_mut() {
                if hc {
                    s.tainted_const = true;
                }
                s.facts.ids.push(id);
            }
        }
    }
    fn on_const(&mut self, a: &[Attribute], id: &Ident, ty: &Type, e: &Expr) {
        self.with_td(a, |w| {
            let agy = has_agy_token(&id.to_string());
            w.agy_d += usize::from(agy);
            w.check_const(&id.to_string(), ty, e);
            let push_scope = w.scopes.is_empty();
            if push_scope {
                w.scopes.push(Scope {
                    name: id.to_string(),
                    in_test: w.test_d > 0,
                    ret_path: false,
                    ..Scope::default()
                });
            }
            w.visit_expr(e);
            if push_scope && let Some(s) = w.scopes.pop() {
                w.done.push(s);
            }
            w.agy_d -= usize::from(agy);
        });
    }
}

fn safe_insert(call: &ExprMethodCall) -> bool {
    let Some(first) = call.args.first() else {
        return false;
    };
    let ff = scan_e(first);
    let cred = call.args.iter().any(|a| {
        scan_e(a).strs.iter().any(|s| {
            let l = s.0.to_ascii_lowercase();
            l.contains(".gemini") || l.contains("antigravity-cli")
        })
    });
    ff.strs.len() == 1 && ff.strs[0].0.eq_ignore_ascii_case("agy_home") && !cred
}
fn safe_assert(mac: &Macro, imp: &ImpChain<'_>) -> bool {
    let Some(es) = mac_exprs(mac) else {
        return false;
    };
    let mut f = Facts::default();
    es.iter().for_each(|e| f.visit_expr(e));
    let io = f
        .calls
        .iter()
        .any(|c| matches!(classify_fs(c, imp), Some("read" | "write")))
        || f.methods
            .iter()
            .any(|m| matches!(m.0.as_str(), "read_dir" | "read_link" | "canonicalize"));
    f.methods.iter().any(|m| m.0 == "exists") && !io
}

impl<'ast> Visit<'ast> for Walker<'_> {
    fn visit_block(&mut self, b: &'ast Block) {
        let items: Vec<&Item> = b
            .stmts
            .iter()
            .filter_map(|s| match s {
                Stmt::Item(it) => Some(it),
                _ => None,
            })
            .collect();
        self.push_block_frame(items);
        visit::visit_block(self, b);
        self.block_imps.pop();
    }
    fn visit_item(&mut self, item: &'ast Item) {
        match item {
            Item::Mod(m) => self.with_td(&m.attrs, |w| {
                let agy = has_agy_token(&m.ident.to_string());
                let nested = !w.block_imps.is_empty();
                if nested && let Some((_, sub)) = &m.content {
                    w.push_block_frame(sub.iter().collect());
                }
                w.agy_d += usize::from(agy);
                visit::visit_item_mod(w, m);
                w.agy_d -= usize::from(agy);
                if nested && m.content.is_some() {
                    w.block_imps.pop();
                }
            }),
            Item::Impl(im) => self.with_td(&im.attrs, |w| {
                let agy = ty_has_agy(&im.self_ty)
                    || im.trait_.as_ref().is_some_and(|(_, p, _)| path_has_agy(p));
                w.agy_d += usize::from(agy);
                visit::visit_item_impl(w, im);
                w.agy_d -= usize::from(agy);
            }),
            Item::Trait(tr) if self.skip(&tr.attrs) => {}
            Item::Const(c) => self.on_const(&c.attrs, &c.ident, &c.ty, &c.expr),
            Item::Static(s) => self.on_const(&s.attrs, &s.ident, &s.ty, &s.expr),
            Item::Fn(f) => self.enter_fn(&f.sig, &f.attrs, &f.block),
            Item::Macro(m) => {
                if !self.skip(&m.attrs) {
                    self.visit_macro(&m.mac, true);
                }
            }
            _ => visit::visit_item(self, item),
        }
    }
    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        match item {
            ImplItem::Const(c) => self.on_const(&c.attrs, &c.ident, &c.ty, &c.expr),
            ImplItem::Fn(f) => self.enter_fn(&f.sig, &f.attrs, &f.block),
            ImplItem::Macro(m) => {
                if !self.skip(&m.attrs) {
                    self.visit_macro(&m.mac, true);
                }
            }
            _ => visit::visit_impl_item(self, item),
        }
    }
    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        match item {
            TraitItem::Fn(f) => {
                if let Some(b) = &f.default {
                    self.enter_fn(&f.sig, &f.attrs, b);
                }
            }
            TraitItem::Const(c) => {
                if let Some((_, e)) = &c.default {
                    self.on_const(&c.attrs, &c.ident, &c.ty, e);
                }
            }
            _ => visit::visit_trait_item(self, item),
        }
    }
    fn visit_arm(&mut self, arm: &'ast Arm) {
        if self.skip(&arm.attrs) {
            return;
        }
        let claude = self.mode == ForbiddenFlags
            && arm.guard.is_none()
            && ((self.path == AF_CLI_PATH
                && matches!(&arm.pat, Pat::Tuple(PatTuple { elems, .. }) if elems.len() == 2 && pat_ends(&elems[0], &["Self", "FullBypass"]) && pat_ends(&elems[1], &["SupportedProvider", "Claude"])))
                || (self.path == ATTACH_PLAN_PATH
                    && pat_ends(&arm.pat, &["SupportedProvider", "Claude"])));
        self.visit_pat(&arm.pat);
        if let Some((_, g)) = &arm.guard {
            self.visit_expr(g);
        }
        self.claude_d += usize::from(claude);
        let agy = arm.guard.is_none() && pat_has_agy(&arm.pat);
        self.agy_d += usize::from(agy);
        self.visit_expr(&arm.body);
        self.agy_d -= usize::from(agy);
        self.claude_d -= usize::from(claude);
    }
    fn visit_local(&mut self, local: &'ast Local) {
        if self.skip(&local.attrs) {
            return;
        }
        if self.mode == Subcommand
            && ok_sub(self.path)
            && let Some(init) = &local.init
        {
            let mut pat = &local.pat;
            while let Pat::Type(PatType { pat: p, .. })
            | Pat::Reference(PatReference { pat: p, .. }) = pat
            {
                pat = p;
            }
            let (mut e, mut has_arg) = (&*init.expr, false);
            while let Expr::MethodCall(mc) = unwrap_e(e) {
                if matches!(mc.method.to_string().as_str(), "arg" | "args") {
                    has_arg = true;
                    break;
                }
                e = &mc.receiver;
            }
            if let Pat::Ident(pi) = pat
                && !has_arg
                && spawn_root(&init.expr, &self.imp_chain(), false).0
                && let Some(s) = self.scopes.last_mut()
            {
                s.pending.insert(pi.ident.to_string());
            }
        }
        let agy = pat_has_agy(&local.pat);
        self.agy_d += usize::from(agy);
        visit::visit_local(self, local);
        self.agy_d -= usize::from(agy);
    }
    fn visit_field_value(&mut self, fv: &'ast FieldValue) {
        if self.skip(&fv.attrs) {
            return;
        }
        let prev = self.field.take();
        let agy = if let Member::Named(id) = &fv.member {
            let name = id.to_string();
            let hit = has_agy_token(&name);
            self.field = Some(name);
            hit
        } else {
            false
        };
        self.agy_d += usize::from(agy);
        visit::visit_field_value(self, fv);
        self.agy_d -= usize::from(agy);
        self.field = prev;
    }
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::Local(l) if self.skip(&l.attrs) => {}
            Stmt::Macro(m) => {
                if !self.skip(&m.attrs) {
                    self.visit_macro(&m.mac, false);
                }
            }
            _ => visit::visit_stmt(self, stmt),
        }
    }
    fn visit_lit(&mut self, lit: &'ast Lit) {
        if let Some((v, l)) = lit_str(lit) {
            self.handle_str(&v, l);
        }
    }
    fn visit_path_segment(&mut self, seg: &'ast PathSegment) {
        let n = seg.ident.to_string();
        if self.mode == Keychain && in_words(KEYCHAIN_API_IDENTS, &n) {
            self.emit(ln(seg.ident.span()), MSG_KC_API);
        }
        let hc = self.has_const(&n);
        if let Some(s) = self.scopes.last_mut() {
            if hc {
                s.tainted_const = true;
            }
            s.facts.ids.push(n);
        }
        visit::visit_path_segment(self, seg);
    }
    fn visit_path(&mut self, p: &'ast Path) {
        if self.mode == Keychain
            && p.segments.len() >= 2
            && is_forbidden_kc_ident(self.path, &p.segments[0].ident.to_string())
        {
            self.emit(ln(p.span()), MSG_KC_API);
        }
        visit::visit_path(self, p);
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
        if self.skip(attrs) {
            return;
        }
        match expr {
            Expr::Macro(m) => return self.visit_macro(&m.mac, false),
            Expr::Struct(es)
                if self.mode == LaunchSite
                    && ![PROVIDERS_AGY_PATH, PROVIDERS_GROK_PATH].contains(&self.path) =>
            {
                let s = segs(&es.path);
                let imp = self.imp_chain();
                if (s.len() >= 2
                    && (s[s.len() - 2] == "TurnTransport"
                        || imp.alias(&s[s.len() - 2]) == Some("tt"))
                    && s[s.len() - 1] == "AcpSession")
                    || (s.len() == 1 && imp.alias(&s[0]) == Some("acp"))
                {
                    self.emit(ln(es.path.span()), MSG_ACP_SESSION);
                }
            }
            Expr::Field(ExprField {
                member: Member::Named(id),
                ..
            }) => {
                if let Some(s) = self.scopes.last_mut() {
                    s.facts.fields.push(id.to_string());
                }
            }
            Expr::Call(c) => self.handle_call(c),
            Expr::MethodCall(c) if !self.handle_method(c) => return,
            _ => {}
        }
        let agy_struct = matches!(expr, Expr::Struct(es) if path_has_agy(&es.path));
        self.agy_d += usize::from(agy_struct);
        visit::visit_expr(self, expr);
        self.agy_d -= usize::from(agy_struct);
    }
}
