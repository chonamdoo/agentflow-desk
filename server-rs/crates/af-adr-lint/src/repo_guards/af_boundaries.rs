use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Violation;
use crate::diff::parse_unified_diff;
use crate::lexer::{CommentKind, CommentSpan, Language, LexedFile, lex_source};
use crate::repo_guards::single_core::{
    VarMap, app_rel, collect_expr_fragments, collect_require_names, collect_var_rhs_map,
    eval_static_str_ctx, has_item, scan_single_core_imports,
};
use crate::repo_guards::ts_tok::{
    JsTok, TokKind, collect_js_module_bindings, decl_rhs_range, eval_static_str, find_expr_end,
    for_each_js_import_spec, is_plain_template, match_require_or_import, matching_close,
    matching_open, split_top_level, strip_outer_parens, tok_dot, tok_ident, tok_punct, tokenize_js,
};
use crate::repo_guards::{
    RepoGuardRule as R, RepoGuardRules, read_source_lossy, run_git, walk_dir_skipping,
};
use crate::rules::contains_word;
use crate::text::{is_word_start, parallel_flat_map_try};

const WALK_SKIP: &[&str] = &[
    "node_modules",
    "dist",
    ".git",
    ".turbo",
    "drizzle",
    "fixtures",
];
const CP_FNS: &str = "spawn|spawnSync|exec|execSync|execFile|execFileSync|fork";
const HELPERS: &str = "spawnResolved|runCommand|runTool|runShell|resolveExecutable|resolveTool|findExecutable|quickLocate|execa|execaSync|execaCommand|execaCommandSync|crossSpawn";
const FS_WRITES: &str = "writeFile|writeFileSync|appendFile|appendFileSync|rename|renameSync|rm|rmSync|rmdir|rmdirSync|unlink|unlinkSync|truncate|truncateSync|mkdir|mkdirSync|cp|cpSync|copyFile|copyFileSync|symlink|symlinkSync|link|linkSync|chmod|chmodSync|chown|chownSync|lchown|lchownSync|utimes|utimesSync|lutimes|open|openSync|createWriteStream";
const TWO_PATH_FS_WRITES: &str =
    "rename|renameSync|cp|cpSync|copyFile|copyFileSync|symlink|symlinkSync|link|linkSync";
const LEDGER: &str =
    "ledger.jsonl|control.jsonl|abort.intent|aborted.json|tools.lock.json|run.lock";
const QA_ALLOWED: &str = "projection-db|projection-git|projection-snapshot|projection-sqlite|projection-store|projection-types|projection-validate";
const NON_CALL: &str =
    "if|for|while|switch|catch|return|throw|typeof|await|yield|new|import|require|function|class";
const LOCKED: &str = "afPath|afExe|afBin|afCommand|lockedAf|resolveLockedAfPath|readLockedAfPath";
const EXCUSES: &str = "do not remove|don't remove|too risky|fine for now|temporary hack|quick hack|workaround for our";
const NARRATING: &str = "increment|decrement|return the result|return result|return the value|return value|loop over|loop through|check if|import |helper function|end of ";
const CODE_KW: &str =
    "const|let|var|return|import|export|function|class|if|for|while|switch|try|catch|await";
const ALLOWED_FILES: &str = "apps/server/src/af/invoke.ts";
const AF_OWNED: &str = "apps/server/src/routes/body-limit.ts|scripts/desk-metrics.mjs";

struct Ctx<'a> {
    rel: &'a str,
    lex: &'a LexedFile,
    out: &'a mut Vec<Violation>,
}

impl<'a> Ctx<'a> {
    fn hit_line(&mut self, rule: R, line: usize, call: &str) {
        let kind = match rule {
            R::NoAfOutsideInvoker => "af/afx invocation",
            R::NoRoleInputOutsideWake => "role input outside wake.ts",
            R::NoDirectAfLedgerWrite => "direct .agent-flow ledger/control write",
            R::NoAfImportFromQa => "af invoker/mutator import from qa",
            R::NoDirectAfImportInBots => "direct af import in bots",
            R::NoExtensionProcessOrCoreImport => "process or core import in extension",
            R::NoFocusedTest => "focused test (.only/fit/fdescribe)",
            R::NoUnreasonedTestSkip => "skipped or todo test",
            R::NoLowValueComments => "ADR-0001 low-value comment",
            _ => "boundary violation",
        };
        self.out.push(Violation {
            rule: rule.as_str(),
            path: self.rel.into(),
            line,
            message: format!("forbidden {kind} via {call}"),
        });
    }

    fn hit(&mut self, rule: R, offset: usize, call: &str) {
        self.hit_line(rule, self.lex.line_of_offset(offset), call);
    }

    fn emit_comments(&mut self, only: Option<&BTreeSet<usize>>) {
        for c in &self.lex.comments {
            if only.is_none_or(|s| s.contains(&c.start_line))
                && let Some(r) = classify_comment(c)
            {
                self.hit_line(R::NoLowValueComments, c.start_line, r);
            }
        }
    }
}

fn is_word_b(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_cp(s: &str) -> bool {
    s == "child_process" || s == "node:child_process"
}

fn is_proc(s: &str) -> bool {
    has_item(CP_FNS, s) || has_item(HELPERS, s)
}

fn before_opt(t: &[JsTok], i: usize) -> Option<usize> {
    i.checked_sub(usize::from(i > 0 && t[i - 1].kind == TokKind::OptChain) + 1)
}

fn skip_while(b: &[u8], mut i: usize, f: fn(&u8) -> bool) -> usize {
    while b.get(i).is_some_and(f) {
        i += 1;
    }
    i
}

fn extract_chain(t: &[JsTok], mut i: usize, src: &str) -> Option<(usize, String, Vec<String>)> {
    let mut props = Vec::new();
    loop {
        if tok_punct(t, i, b']') {
            let bo = matching_open(t, i)?;
            props.push(eval_static_str(&t[bo + 1..i], src)?);
            i = before_opt(t, bo)?;
        } else {
            let n = tok_ident(t, i)?;
            if i >= 2 && tok_dot(t, i - 1) {
                props.push(n.into());
                i -= 2;
            } else {
                props.reverse();
                return Some((i, n.into(), props));
            }
        }
    }
}

fn call_chain(t: &[JsTok], open: usize, src: &str) -> Option<(usize, usize, String, Vec<String>)> {
    let close = tok_punct(t, open, b'(').then(|| matching_close(t, open))??;
    let (si, root, props) = extract_chain(t, before_opt(t, open)?, src)?;
    Some((close, si, root, props))
}

pub fn scan_af_boundaries(
    root: &Path,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) -> Result<(), String> {
    scan_dir(root, root, None, rules, out)
}

pub(crate) fn scan_af_boundaries_in_repo(
    root: &Path,
    staged: Option<&BTreeSet<String>>,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) -> Result<(), String> {
    for sub in ["app", "extensions"] {
        let dir = root.join(sub);
        if dir.is_dir() {
            scan_dir(&dir, root, staged, rules, out)?;
        }
    }
    Ok(())
}

fn scan_dir(
    walk_root: &Path,
    rel_base: &Path,
    staged: Option<&BTreeSet<String>>,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) -> Result<(), String> {
    let mut files = Vec::new();
    walk_dir_skipping(walk_root, rel_base, WALK_SKIP, &mut files)?;
    let targets: Vec<_> = files
        .into_iter()
        .filter(|(_, rel)| {
            let l = app_rel(rel);
            let is_test = rel.contains(".test.") || rel.contains(".spec.");
            let is_js = matches!(Language::from_path(l), Some(Language::TsJs { .. }));
            let allow = has_item(ALLOWED_FILES, l)
                || l.split('/')
                    .any(|s| has_item("test|tests|e2e|__tests__", s));
            !(l.ends_with(".d.ts")
                || l.ends_with(".d.mts")
                || !is_js
                || staged.is_some_and(|s| !s.contains(rel))
                || (!is_test && allow))
        })
        .collect();
    let found = parallel_flat_map_try(&targets, 16, |(full, rel), local| {
        let is_test = rel.contains(".test.") || rel.contains(".spec.");
        if let Some(src) = read_source_lossy(full)? {
            if is_test {
                scan_test_hygiene_with_rules(&src, rel, rules, local);
            } else {
                scan_af_boundaries_source(rel, &src, rules, local);
            }
        }
        Ok(())
    })?;
    out.extend(found);
    Ok(())
}

pub fn scan_af_boundaries_source(
    rel: &str,
    src: &str,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) {
    let Some(lang @ Language::TsJs { .. }) = Language::from_path(rel) else {
        return;
    };
    let lex = lex_source(lang, src);
    let toks = tokenize_js(&lex);
    let mut ctx = Ctx {
        rel,
        lex: &lex,
        out,
    };
    if rules.is_enabled(R::NoRoleInputOutsideWake) {
        scan_role_wake(&mut ctx, &toks);
    }
    if rules.is_enabled(R::NoDirectAfLedgerWrite) {
        scan_direct_ledger(&mut ctx, &toks);
    }
    if rules.is_enabled(R::NoAfImportFromQa) {
        scan_qa_imports(&mut ctx, &toks);
    }
    scan_single_core_imports(rel, &lex, &toks, rules, ctx.out);
    let l = app_rel(rel);
    if rules.is_enabled(R::NoLowValueComments)
        && (l.starts_with("apps/server/src/af/") || has_item(AF_OWNED, l))
    {
        ctx.emit_comments(None);
    }
    if rules.is_enabled(R::NoAfOutsideInvoker) {
        scan_af_spawns(&mut ctx, &toks);
    }
}

pub fn scan_test_hygiene(src: &str, rel: &str, out: &mut Vec<Violation>) {
    scan_test_hygiene_with_rules(src, rel, &RepoGuardRules::all(), out);
}

pub fn scan_diff_low_value_comments(root: &Path, base_ref: &str) -> Result<Vec<Violation>, String> {
    let top = run_git(root, &["rev-parse", "--show-toplevel"])?;
    let git_top = Path::new(top.trim_end_matches(['\r', '\n']));
    let diff = run_git(root, &["diff", "--unified=0", base_ref, "--", "."])?;
    let mut out = Vec::new();
    for fd in parse_unified_diff(&diff) {
        let added = fd.added_line_numbers();
        let Some(rel) = fd.new_path.as_deref() else {
            continue;
        };
        let Some(lang @ Language::TsJs { .. }) = (!added.is_empty())
            .then(|| Language::from_path(rel))
            .flatten()
        else {
            continue;
        };
        if let Some(raw) = read_source_lossy(&git_top.join(rel))? {
            let lex = lex_source(lang, &raw);
            Ctx {
                rel,
                lex: &lex,
                out: &mut out,
            }
            .emit_comments(Some(&added));
        }
    }
    Ok(out)
}

fn has_dot_af_path(s: &[JsTok], i: usize) -> bool {
    tok_dot(s, i)
        && tok_ident(s, i + 1) == Some("af")
        && tok_dot(s, i + 2)
        && tok_ident(s, i + 3) == Some("path")
}

fn is_dot_tracked(r: &str, p: &str, ns: &BTreeSet<String>) -> bool {
    (ns.contains(r) && is_proc(p))
        || has_item(HELPERS, p)
        || ((r == "this" || r == "supervisor") && has_item(CP_FNS, p) && p != "exec")
}

fn rhs_taints(rhs: &[JsTok]) -> bool {
    (0..rhs.len()).any(|k| {
        has_dot_af_path(rhs, k)
            || (matches!(
                tok_ident(rhs, k),
                Some("resolveLockedAfPath" | "readLockedAfPath")
            ) && tok_punct(rhs, k + 1, b'('))
    })
}

fn path_alias(inner: &[JsTok]) -> Option<String> {
    split_top_level(inner, b',').into_iter().find_map(|it| {
        (tok_ident(it, 0) == Some("path")).then(|| {
            if tok_punct(it, 1, b':') {
                tok_ident(it, 2).map(str::to_string)
            } else {
                Some("path".into())
            }
        })?
    })
}

fn scan_af_spawns(c: &mut Ctx<'_>, t: &[JsTok]) {
    let src = &c.lex.normalized_source;
    let (ns, map) = collect_js_module_bindings(
        t,
        src,
        |s| is_cp(s) || s == "cross-spawn" || s == "execa" || s.starts_with("execa/"),
        is_cp,
    );
    let mut calls: BTreeSet<String> = map.into_keys().collect();
    let mut tainted = BTreeSet::new();
    for i in 0..t.len() {
        let decl = tok_ident(t, i).is_some_and(|k| has_item("const|let|var", k));
        if decl
            && let Some(name) = tok_ident(t, i + 1)
            && let Some((rs, re)) = decl_rhs_range(t, i + 2)
        {
            let rhs = &t[rs..re];
            let p = if tok_ident(rhs, 0) == Some("promisify") {
                1
            } else if tok_ident(rhs, 0).is_some()
                && tok_punct(rhs, 1, b'.')
                && tok_ident(rhs, 2) == Some("promisify")
            {
                3
            } else {
                0
            };
            if p > 0
                && tok_punct(rhs, p, b'(')
                && let Some(cl) = matching_close(rhs, p)
            {
                let ok = match &rhs[p + 1..cl] {
                    [a] => matches!(&a.kind, TokKind::Ident(s) if calls.contains(s) || is_proc(s)),
                    [h, d, x] => {
                        d.kind == TokKind::Punct(b'.')
                            && matches!(&h.kind, TokKind::Ident(s) if ns.contains(s))
                            && matches!(&x.kind, TokKind::Ident(s) if has_item(CP_FNS, s))
                    }
                    _ => false,
                };
                if ok {
                    calls.insert(name.into());
                }
            }
            if rhs_taints(rhs) {
                tainted.insert(name.into());
            }
        } else if decl
            && tok_punct(t, i + 1, b'{')
            && let Some(cl) = matching_close(t, i + 1)
            && let Some((rs, re)) = decl_rhs_range(t, cl + 1)
        {
            let (pat, rhs) = (&t[i + 2..cl], strip_outer_parens(&t[rs..re]));
            for j in 0..pat.len() {
                if tok_ident(pat, j) == Some("af")
                    && tok_punct(pat, j + 1, b':')
                    && tok_punct(pat, j + 2, b'{')
                    && let Some(a) =
                        matching_close(pat, j + 2).and_then(|ic| path_alias(&pat[j + 3..ic]))
                {
                    tainted.insert(a);
                }
            }
            if rhs.len() >= 2
                && tok_dot(rhs, rhs.len() - 2)
                && tok_ident(rhs, rhs.len() - 1) == Some("af")
                && let Some(a) = path_alias(pat)
            {
                tainted.insert(a);
            }
        } else if let Some(n) = tok_ident(t, i)
            && (i == 0 || !tok_dot(t, i - 1))
            && tok_punct(t, i + 1, b'=')
            && !tok_punct(t, i + 2, b'=')
            && t.get(i + 2).map(|x| &x.kind) != Some(&TokKind::Arrow)
            && rhs_taints(&t[i + 2..find_expr_end(t, i + 2)])
        {
            tainted.insert(n.into());
        }
    }
    for open in 0..t.len() {
        if tok_punct(t, open, b'(')
            && let Some(close) = matching_close(t, open)
            && let Some((off, label)) = resolve_spawn_call(t, open, src, &ns, &calls)
        {
            let args = &t[open + 1..close];
            let bad = args.iter().enumerate().any(|(i, x)| match &x.kind {
                TokKind::Str(s) | TokKind::Template(s) => {
                    matches!(s.as_str(), "af" | "afx")
                        || "/af|\\af|/afx|\\afx".split('|').any(|p| s.ends_with(p))
                        || shell_invokes_af(s, 0)
                }
                TokKind::Ident(n) => {
                    has_item(LOCKED, n)
                        || ((i == 0 || !tok_dot(args, i - 1)) && tainted.contains(n))
                }
                TokKind::Punct(b'.') | TokKind::OptChain => has_dot_af_path(args, i),
                _ => false,
            });
            if bad {
                c.hit(R::NoAfOutsideInvoker, off, &label);
            }
        }
    }
}

fn resolve_spawn_call(
    t: &[JsTok],
    open: usize,
    src: &str,
    ns: &BTreeSet<String>,
    calls: &BTreeSet<String>,
) -> Option<(usize, String)> {
    let end = before_opt(t, open)?;
    let chain = if tok_punct(t, end, b')')
        && let Some(po) = matching_open(t, end)
        && end > po + 3
        && t[po + 1].kind == TokKind::Num("0".into())
        && tok_punct(t, po + 2, b',')
        && let Some((_, r, p)) = extract_chain(&t[po + 3..end], end - po - 4, src)
    {
        Some((t[po].offset, r, p, tok_punct(t, end - 1, b']'), true))
    } else if let Some((si, r, p)) = extract_chain(t, end, src) {
        let kw = p.is_empty()
            && (has_item(NON_CALL, &r)
                || (si > 0 && matches!(tok_ident(t, si - 1), Some("function" | "class"))));
        let off = t[if p.len() > 1 { end } else { si }].offset;
        (!kw).then_some((off, r, p, tok_punct(t, end, b']'), false))
    } else {
        None
    };
    if let Some((off, root, props, br, ind)) = chain {
        if props.is_empty() {
            return (calls.contains(&root) || is_proc(&root)).then_some((off, root));
        }
        if ind && props.len() > 1 {
            return None;
        }
        let p = &props[props.len() - 1];
        let r = if props.len() == 1 {
            &root
        } else {
            &props[props.len() - 2]
        };
        if br {
            return ((ns.contains(r) && (!ind || is_proc(p))) || (!ind && has_item(HELPERS, p)))
                .then(|| (off, format!("{r}[\"{p}\"]")));
        }
        if is_dot_tracked(r, p, ns) {
            return Some((off, format!("{r}.{p}")));
        }
        return None;
    }
    let prop = tok_ident(t, end).filter(|_| end >= 2 && tok_dot(t, end - 1))?;
    let oi = end - 2;
    if tok_punct(t, oi, b')')
        && let Some(po) = matching_open(t, oi)
        && is_proc(prop)
    {
        let (idx, sl) = if po > 0 && tok_ident(t, po - 1) == Some("require") {
            (po - 1, &t[po - 1..=oi])
        } else {
            (po, &t[po + 1..oi])
        };
        if match_require_or_import(sl, src).is_some_and(|s| is_cp(&s)) {
            return Some((t[idx].offset, format!("child_process.{prop}")));
        }
    }
    has_item(HELPERS, prop).then(|| (t[end].offset, prop.into()))
}

fn shell_invokes_af(raw: &str, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }
    let body = raw.replace("\\n", "\n");
    let (bytes, mut i) = (body.as_bytes(), 0usize);
    while i < bytes.len() {
        if bytes[i] == b'-' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            let j = skip_while(bytes, i + 1, u8::is_ascii_alphabetic);
            if j > i + 1
                && bytes[j - 1] == b'c'
                && bytes.get(j).is_some_and(u8::is_ascii_whitespace)
            {
                let k = skip_while(bytes, j, u8::is_ascii_whitespace);
                if matches!(bytes.get(k), Some(b'"' | b'\''))
                    && let Some((inner, next)) = read_shell_tok(&body, k)
                {
                    if shell_invokes_af(&inner, depth + 1) {
                        return true;
                    }
                    i = next;
                    continue;
                }
            }
        }
        i += 1;
    }
    let norm = body
        .replace("&&", "\n")
        .replace("||", "\n")
        .replace("$(", "\n");
    for seg in norm.split([';', '|', '\n', '\r', '`', '(', ')']) {
        let mut cur = 0usize;
        while let Some((tok, next)) = read_shell_tok(seg, cur) {
            cur = next;
            if tok.split_once('=').is_some_and(|(l, _)| {
                l.bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                    && l.bytes().all(is_word_b)
            }) {
                continue;
            }
            let base = tok.rsplit(['/', '\\']).next().unwrap_or("");
            if !has_item("exec|command|env|nohup|time|nice|sudo", base) {
                if base == "af" || base == "afx" {
                    return true;
                }
                break;
            }
        }
    }
    false
}

fn read_shell_tok(seg: &str, i: usize) -> Option<(String, usize)> {
    let b = seg.as_bytes();
    let i = skip_while(b, i, u8::is_ascii_whitespace);
    let (outer, start) = match *b.get(i)? {
        q @ (b'"' | b'\'') => (Some(q as char), i + 1),
        _ => (None, i),
    };
    let (mut val, mut q, mut chars) = (String::new(), outer, seg[start..].char_indices());
    while let Some((off, ch)) = chars.next() {
        match (q, ch) {
            (_, '\\') => val.push(chars.next().map_or('\\', |(_, e)| e)),
            (Some(iq), c) if c == iq && outer.is_some() => {
                return Some((val, start + off + c.len_utf8()));
            }
            (Some(iq), c) if c == iq => q = None,
            (Some(_), c) => val.push(c),
            (None, '"' | '\'') => q = Some(ch),
            (None, c) if c.is_ascii_whitespace() || ";|&()<>".contains(c) => {
                return Some((val, start + off));
            }
            (None, c) => val.push(c),
        }
    }
    Some((val, seg.len()))
}

fn scan_role_wake(c: &mut Ctx<'_>, t: &[JsTok]) {
    let local = app_rel(c.rel);
    if local == "apps/server/src/af/wake.ts" {
        return;
    }
    let in_orch = local.starts_with("apps/server/src/services/orchestration/");
    let opt = |k: usize| k + usize::from(t.get(k).is_some_and(|x| x.kind == TokKind::OptChain));
    for i in 0..t.len() {
        if !tok_dot(t, i) {
            continue;
        }
        if let Some(m @ ("sendRoleInput" | "steerRoleInput")) = tok_ident(t, i + 1)
            && tok_punct(t, opt(i + 2), b'(')
        {
            c.hit(R::NoRoleInputOutsideWake, t[i].offset, m);
        } else if in_orch
            && tok_ident(t, i + 1) == Some("sessions")
            && tok_dot(t, i + 2)
            && let Some(op @ ("send" | "steer")) = tok_ident(t, i + 3)
            && tok_punct(t, opt(i + 4), b'(')
        {
            c.hit(
                R::NoRoleInputOutsideWake,
                t[i].offset,
                &format!("sessions.{op}"),
            );
        }
    }
}

fn is_fs_spec(s: &str) -> bool {
    has_item("fs|node:fs|fs/promises|node:fs/promises", s)
}

fn register_fs_object_pattern(
    inner: &[JsTok],
    fs_ns: &mut BTreeSet<String>,
    fs_calls: &mut BTreeMap<String, String>,
) {
    for item in split_top_level(inner, b',') {
        if item.is_empty() {
            continue;
        }
        let orig = match &item[0].kind {
            TokKind::Ident(s) | TokKind::Str(s) => s.as_str(),
            _ => continue,
        };
        let local = if tok_punct(item, 1, b':') {
            tok_ident(item, 2)
        } else {
            Some(orig)
        };
        let Some(local) = local else { continue };
        if orig == "promises" {
            fs_ns.insert(local.into());
        } else if has_item(FS_WRITES, orig) {
            fs_calls.insert(local.into(), orig.into());
        }
    }
}

fn extract_fs_module_load(
    rhs: &[JsTok],
    at: usize,
    all: &[JsTok],
    consts: &VarMap,
    req_names: &BTreeSet<String>,
    src: &str,
) -> Option<String> {
    let r0 = strip_outer_parens(rhs);
    let r = strip_outer_parens(if tok_ident(r0, 0) == Some("await") {
        &r0[1..]
    } else {
        r0
    });
    if let Some(spec) = match_require_or_import(r, src) {
        return is_fs_spec(&spec).then_some(spec);
    }
    let check_call = |open: usize| -> Option<String> {
        let close = matching_close(r, open)?;
        (close + 1 == r.len()).then_some(())?;
        let arg0 = split_top_level(&r[open + 1..close], b',')
            .into_iter()
            .next()?;
        let spec = eval_static_str_ctx(arg0, at, all, consts, src, 0)?;
        is_fs_spec(&spec).then_some(spec)
    };
    if let Some(name) = tok_ident(r, 0)
        && (name == "import" || req_names.contains(name))
    {
        let open = if tok_punct(r, 1, b'(') {
            Some(1)
        } else if name == "require"
            && r.get(1).is_some_and(|x| x.kind == TokKind::OptChain)
            && tok_punct(r, 2, b'(')
        {
            Some(2)
        } else {
            None
        };
        if let Some(o) = open {
            return check_call(o);
        }
    }
    if tok_ident(r, 0).is_some()
        && tok_dot(r, 1)
        && matches!(tok_ident(r, 2), Some("require" | "getBuiltinModule"))
        && tok_punct(r, 3, b'(')
    {
        return check_call(3);
    }
    let cr_open = if tok_ident(r, 0) == Some("createRequire") && tok_punct(r, 1, b'(') {
        Some(1)
    } else if tok_ident(r, 0).is_some()
        && tok_dot(r, 1)
        && tok_ident(r, 2) == Some("createRequire")
        && tok_punct(r, 3, b'(')
    {
        Some(3)
    } else {
        None
    };
    if let Some(o1) = cr_open
        && let Some(c1) = matching_close(r, o1)
        && tok_punct(r, c1 + 1, b'(')
    {
        return check_call(c1 + 1);
    }
    None
}

fn resolve_fs_alias(
    rhs: &[JsTok],
    fs_ns: &BTreeSet<String>,
    fs_calls: &BTreeMap<String, String>,
) -> Option<String> {
    let s = strip_outer_parens(rhs);
    if let [tok] = s
        && let TokKind::Ident(name) = &tok.kind
    {
        return fs_calls.get(name).cloned();
    }
    if let Some((si, root, props)) = extract_chain(s, s.len().checked_sub(1)?, "")
        && si == 0
    {
        match props.as_slice() {
            [p] if fs_ns.contains(&root) && has_item(FS_WRITES, p) => return Some(p.clone()),
            [pr, p] if pr == "promises" && fs_ns.contains(&root) && has_item(FS_WRITES, p) => {
                return Some(p.clone());
            }
            _ => {}
        }
    }
    None
}

fn strip_promises_suffix(rhs: &[JsTok]) -> &[JsTok] {
    if rhs.len() >= 3
        && tok_dot(rhs, rhs.len() - 2)
        && tok_ident(rhs, rhs.len() - 1) == Some("promises")
    {
        &rhs[..rhs.len() - 2]
    } else {
        rhs
    }
}

fn collect_extra_fs_bindings(
    t: &[JsTok],
    src: &str,
    consts: &VarMap,
    req_names: &BTreeSet<String>,
    fs_ns: &mut BTreeSet<String>,
    fs_calls: &mut BTreeMap<String, String>,
) {
    for i in 0..t.len() {
        if tok_ident(t, i).is_some_and(|k| has_item("const|let|var", k))
            && (i == 0 || !tok_dot(t, i - 1))
        {
            if let Some(name) = tok_ident(t, i + 1)
                && let Some((rs, re)) = decl_rhs_range(t, i + 2)
            {
                let rhs = strip_outer_parens(&t[rs..re]);
                let base_rhs = strip_promises_suffix(rhs);
                if extract_fs_module_load(base_rhs, i, t, consts, req_names, src).is_some()
                    || (rhs.len() == 3
                        && tok_dot(rhs, 1)
                        && tok_ident(rhs, 2) == Some("promises")
                        && tok_ident(rhs, 0).is_some_and(|r| fs_ns.contains(r)))
                {
                    fs_ns.insert(name.into());
                } else if let Some(orig) = resolve_fs_alias(rhs, fs_ns, fs_calls) {
                    fs_calls.insert(name.into(), orig);
                }
            } else if tok_punct(t, i + 1, b'{')
                && let Some(cl) = matching_close(t, i + 1)
                && let Some((rs, re)) = decl_rhs_range(t, cl + 1)
            {
                let rhs = strip_outer_parens(&t[rs..re]);
                let base_rhs = strip_promises_suffix(rhs);
                let pat = &t[i + 2..cl];
                let from_ns = rhs.len() == 1
                    && tok_ident(rhs, 0).is_some_and(|r| fs_ns.contains(r))
                    || (rhs.len() == 3
                        && tok_dot(rhs, 1)
                        && tok_ident(rhs, 2) == Some("promises")
                        && tok_ident(rhs, 0).is_some_and(|r| fs_ns.contains(r)));
                if from_ns
                    || extract_fs_module_load(base_rhs, i, t, consts, req_names, src).is_some()
                {
                    register_fs_object_pattern(pat, fs_ns, fs_calls);
                }
            }
        }
        if tok_dot(t, i)
            && tok_ident(t, i + 1) == Some("then")
            && tok_punct(t, i + 2, b'(')
            && let Some(cl) = matching_close(t, i + 2)
            && i >= 1
            && tok_punct(t, i - 1, b')')
            && let Some(lo) = matching_open(t, i - 1)
        {
            let mut obj_start = lo;
            if obj_start > 0
                && tok_ident(t, obj_start - 1)
                    .is_some_and(|n| n == "import" || req_names.contains(n))
            {
                obj_start -= 1;
            }
            if extract_fs_module_load(&t[obj_start..i], i, t, consts, req_names, src).is_some() {
                let cb = split_top_level(&t[i + 3..cl], b',')
                    .into_iter()
                    .next()
                    .map(strip_outer_parens)
                    .unwrap_or(&[]);
                let param = if tok_punct(cb, 0, b'(')
                    && let Some(pc) = matching_close(cb, 0)
                {
                    &cb[1..pc]
                } else {
                    cb
                };
                if let Some(p) = tok_ident(param, 0) {
                    fs_ns.insert(p.into());
                } else if tok_punct(param, 0, b'{')
                    && let Some(pc) = matching_close(param, 0)
                {
                    register_fs_object_pattern(&param[1..pc], fs_ns, fs_calls);
                }
            }
        }
    }
}

fn resolve_inline_fs_call(
    t: &[JsTok],
    open: usize,
    src: &str,
    consts: &VarMap,
    req_names: &BTreeSet<String>,
) -> Option<(usize, String, String, bool)> {
    let mut end = before_opt(t, open)?;
    let mut is_cab = false;
    if end >= 2
        && tok_dot(t, end - 1)
        && matches!(tok_ident(t, end), Some("call" | "apply" | "bind"))
    {
        is_cab = true;
        end -= 2;
    }
    let prop =
        tok_ident(t, end).filter(|p| has_item(FS_WRITES, p) && end >= 2 && tok_dot(t, end - 1))?;
    let mut recv_end = end - 2;
    let mut has_promises = false;
    if recv_end >= 2 && tok_dot(t, recv_end - 1) && tok_ident(t, recv_end) == Some("promises") {
        has_promises = true;
        recv_end -= 2;
    }
    if !tok_punct(t, recv_end, b')') {
        return None;
    }
    let po = matching_open(t, recv_end)?;
    let start = if po > 0
        && tok_ident(t, po - 1).is_some_and(|n| n == "import" || req_names.contains(n))
    {
        po - 1
    } else if po >= 3
        && tok_dot(t, po - 2)
        && matches!(tok_ident(t, po - 1), Some("require" | "getBuiltinModule"))
        && tok_ident(t, po - 3).is_some()
    {
        po - 3
    } else if po > 0
        && tok_punct(t, po - 1, b')')
        && let Some(o1) = matching_open(t, po - 1)
    {
        if o1 > 0 && tok_ident(t, o1 - 1) == Some("createRequire") {
            o1 - 1
        } else if o1 >= 3 && tok_dot(t, o1 - 2) && tok_ident(t, o1 - 1) == Some("createRequire") {
            o1 - 3
        } else {
            return None;
        }
    } else {
        po
    };
    extract_fs_module_load(&t[start..=recv_end], start, t, consts, req_names, src)?;
    let label = if has_promises {
        format!("fs.promises.{prop}")
    } else {
        format!("fs.{prop}")
    };
    Some((t[start].offset, label, prop.into(), is_cab))
}

fn scan_direct_ledger(c: &mut Ctx<'_>, t: &[JsTok]) {
    let src = &c.lex.normalized_source;
    let (mut fs_ns, raw) = collect_js_module_bindings(t, src, is_fs_spec, |_| true);
    let mut fs_calls = BTreeMap::new();
    for (local, orig) in raw {
        if orig == "promises" {
            fs_ns.insert(local);
        } else if has_item(FS_WRITES, &orig) {
            fs_calls.insert(local, orig);
        }
    }
    let consts = collect_var_rhs_map(t);
    let req_names = collect_require_names(t);
    collect_extra_fs_bindings(t, src, &consts, &req_names, &mut fs_ns, &mut fs_calls);

    for open in 0..t.len() {
        let resolved = if let Some((close, si, root, mut props)) = call_chain(t, open, src) {
            let is_cab = props
                .last()
                .is_some_and(|p| matches!(p.as_str(), "call" | "apply" | "bind"));
            if is_cab {
                props.pop();
            }
            let found = match props.as_slice() {
                [] => fs_calls.get(&root).map(|o| (o.clone(), o.clone())),
                [p] if fs_ns.contains(&root) && has_item(FS_WRITES, p) => {
                    Some((format!("{root}.{p}"), p.clone()))
                }
                [pr, p] if pr == "promises" && fs_ns.contains(&root) && has_item(FS_WRITES, p) => {
                    Some((format!("{root}.promises.{p}"), p.clone()))
                }
                _ => None,
            };
            found.map(|(label, base)| (close, t[si].offset, label, base, is_cab))
        } else {
            tok_punct(t, open, b'(')
                .then(|| matching_close(t, open))
                .flatten()
                .and_then(|close| {
                    resolve_inline_fs_call(t, open, src, &consts, &req_names)
                        .map(|(off, label, base, is_cab)| (close, off, label, base, is_cab))
                })
        };
        let Some((close, off, label, base, is_cab)) = resolved else {
            continue;
        };
        let args = split_top_level(&t[open + 1..close], b',');
        let raw_args = if is_cab {
            args.get(1..).unwrap_or(&[])
        } else {
            &args[..]
        };
        if matches!(base.as_str(), "open" | "openSync")
            && raw_args
                .get(1)
                .and_then(|a| eval_static_str_ctx(a, open, t, &consts, src, 0))
                .as_deref()
                == Some("r")
        {
            continue;
        }
        let mut frags = Vec::new();
        let take = 1 + usize::from(has_item(TWO_PATH_FS_WRITES, &base));
        for arg in raw_args.iter().take(take) {
            collect_expr_fragments(arg, open, t, &consts, src, &mut frags, 0);
        }
        let has_any = |list: &str| {
            frags.iter().any(|r| {
                r.trim()
                    .to_ascii_lowercase()
                    .split(['/', '\\'])
                    .any(|s| has_item(list, s))
            })
        };
        let ok_comp = app_rel(c.rel) == "apps/server/src/af/compositions.ts"
            && has_any("compositions")
            && !has_any("runs|kit|project.json")
            && !has_any(LEDGER);
        if !ok_comp && (has_any(".agent-flow|agent-flow") || has_any(LEDGER)) {
            c.hit(R::NoDirectAfLedgerWrite, off, &label);
        }
    }
}

fn scan_qa_imports(c: &mut Ctx<'_>, t: &[JsTok]) {
    let l = app_rel(c.rel);
    if !l.starts_with("apps/server/src/qa/") && !l.starts_with("apps/server/src/qa-evidence/") {
        return;
    }
    let src = &c.lex.normalized_source;
    for_each_js_import_spec(t, src, |off, spec| {
        if let Some(sub) = resolve_af_subpath(spec, l)
            && !has_item(QA_ALLOWED, &sub)
        {
            c.hit(R::NoAfImportFromQa, off, spec);
        }
    });
}

fn resolve_af_subpath(spec: &str, local_rel: &str) -> Option<String> {
    let raw = spec.trim().replace('\\', "/");
    let c = raw.split(['?', '#']).next().unwrap_or("");
    let pfx = "apps/server/src/af/";
    let joined = if c.starts_with('.') {
        format!("{}/{c}", local_rel.rsplit_once('/').map_or("", |(d, _)| d))
    } else if c.starts_with(pfx) || c == "apps/server/src/af" {
        c.into()
    } else {
        let r = c
            .strip_prefix("af")
            .filter(|r| r.is_empty() || r.starts_with('/'))?;
        format!("{pfx}{}", r.trim_start_matches('/'))
    };
    let mut parts = Vec::new();
    for seg in joined.split('/') {
        if seg == ".." {
            parts.pop();
        } else if !seg.is_empty() && seg != "." {
            parts.push(seg);
        }
    }
    let mut norm = parts.join("/");
    if let Some(ext) = ".tsx|.jsx|.mts|.cts|.mjs|.cjs|.ts|.js"
        .split('|')
        .find(|e| {
            norm.len() > e.len()
                && norm.as_bytes()[norm.len() - e.len()..].eq_ignore_ascii_case(e.as_bytes())
        })
    {
        norm.truncate(norm.len() - ext.len());
    }
    let norm = norm.strip_suffix("/index").unwrap_or(&norm);
    (norm == "apps/server/src/af")
        .then(String::new)
        .or_else(|| norm.strip_prefix(pfx).map(str::to_string))
}

fn scan_test_hygiene_with_rules(
    src: &str,
    rel: &str,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) {
    let lex = lex_source(
        Language::from_path(rel).unwrap_or(Language::TsJs { is_jsx: false }),
        src,
    );
    let (t, mut c) = (
        tokenize_js(&lex),
        Ctx {
            rel,
            lex: &lex,
            out,
        },
    );
    for open in 0..t.len() {
        let Some((close, si, root, props)) = call_chain(&t, open, &c.lex.normalized_source) else {
            continue;
        };
        if props.is_empty() {
            if !(si > 0 && matches!(tok_ident(&t, si - 1), Some("function" | "class"))) {
                let rule = if has_item("fit|fdescribe", &root) {
                    Some(R::NoFocusedTest)
                } else {
                    has_item("xit|xdescribe|xtest", &root).then_some(R::NoUnreasonedTestSkip)
                };
                if let Some(r) = rule.filter(|&r| rules.is_enabled(r)) {
                    c.hit(r, t[si].offset, &root);
                }
            }
            continue;
        }
        if !has_item("it|test|describe|suite|context|specify", &root) {
            continue;
        }
        let args = split_top_level(&t[open + 1..close], b',');
        for prop in &props {
            let (rule, blocked) = match prop.as_str() {
                "only" => (R::NoFocusedTest, true),
                "todo" => (R::NoUnreasonedTestSkip, true),
                "skipIf" => (
                    R::NoUnreasonedTestSkip,
                    always_truthy_skip_if(args.first().copied()),
                ),
                "skip" => (
                    R::NoUnreasonedTestSkip,
                    !is_reasoned_pw_skip(&root, &props, &args, &c.lex.normalized_source),
                ),
                _ => continue,
            };
            if blocked && rules.is_enabled(rule) {
                c.hit(rule, t[si].offset, &format!("{root}.{prop}"));
            }
            break;
        }
    }
}

fn always_truthy_skip_if(arg: Option<&[JsTok]>) -> bool {
    let Some(s) = arg.map(strip_outer_parens).filter(|s| !s.is_empty()) else {
        return true;
    };
    let (neg, inner) = if s[0].kind == TokKind::Punct(b'!') {
        (true, strip_outer_parens(&s[1..]))
    } else {
        (false, s)
    };
    let [tok] = inner else {
        return false;
    };
    match &tok.kind {
        TokKind::Ident(k) if neg => has_item("false|null|undefined", k),
        TokKind::Ident(k) => k == "true",
        TokKind::Num(n) => (n == "0" || n == "0n") == neg,
        TokKind::Str(v) => v.is_empty() == neg,
        _ => false,
    }
}

fn is_reasoned_pw_skip(root: &str, props: &[String], args: &[&[JsTok]], src: &str) -> bool {
    if root != "test" || props != ["skip"] || args.len() != 2 {
        return false;
    }
    let a0 = strip_outer_parens(args[0]);
    if a0.len() == 1 && (matches!(a0[0].kind, TokKind::Str(_)) || is_plain_template(&a0[0], src)) {
        return false;
    }
    let a1 = strip_outer_parens(args[1]);
    if let Some(s) = eval_static_str(a1, src) {
        return !s.trim().is_empty();
    }
    let b = src.as_bytes();
    a1.first().is_some_and(|t| {
        matches!(t.kind, TokKind::Template(_))
            || (t.offset > 0 && b.get(t.offset - 1) == Some(&b'`'))
    }) && a1.last().is_some_and(|t| {
        matches!(t.kind, TokKind::Template(_)) && b.get(t.end.saturating_sub(1)) == Some(&b'`')
    }) && a1
        .iter()
        .any(|t| matches!(&t.kind, TokKind::Template(s) if !s.trim().is_empty()))
}

fn classify_comment(c: &CommentSpan) -> Option<&'static str> {
    let is_line = matches!(
        c.kind,
        CommentKind::Line | CommentKind::DocLine | CommentKind::InnerDocLine
    );
    if !is_line && c.raw.starts_with("/**") && c.raw != "/**/" {
        return None;
    }
    let body: String = if is_line {
        c.raw.strip_prefix("//").unwrap_or(&c.content).trim().into()
    } else {
        let s = c.raw.strip_prefix("/*").unwrap_or(&c.raw);
        s.strip_suffix("*/")
            .unwrap_or(s)
            .lines()
            .map(|l| l.trim_start().strip_prefix('*').unwrap_or(l).trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    if body.is_empty() {
        return Some("empty-comment");
    }
    let lower = body.to_ascii_lowercase();
    let has_w = |list: &str| list.split('|').any(|w| contains_word(&lower, w));
    if has_w("spdx-license-identifier|copyright|licensed under") {
        return None;
    }
    let sw = |p: &str| {
        body.strip_prefix(p)
            .is_some_and(|r| r.bytes().next().is_none_or(|b| !is_word_b(b)))
    };
    let bar = |b: u8| matches!(b, b'-' | b'=' | b'*' | b'#' | b'~' | b'_');
    let strip_opt = |p: &str| {
        lower
            .strip_prefix(p)
            .map(|r| r.strip_prefix("the ").unwrap_or(r))
    };
    let narr = NARRATING.split('|').any(|p| lower.starts_with(p))
        || strip_opt("set ").is_some_and(|r| {
            let w = r.bytes().take_while(|&b| is_word_b(b)).count();
            w > 0 && r[w..].starts_with(" to")
        })
        || strip_opt("initialize ").is_some_and(|r| r.bytes().next().is_some_and(is_word_b));
    if sw("@ts-ignore") || sw("@ts-nocheck") {
        Some("unsafe-ts-suppression")
    } else if sw("@ts-expect-error") && !has_issue_ref(&body) {
        Some("unlinked-ts-expect-error")
    } else if sw("eslint-disable") || sw("biome-ignore") {
        body.split_once(':')
            .is_none_or(|(_, t)| t.trim().is_empty())
            .then_some("unjustified-lint-suppression")
    } else if body.len() >= 4
        && (body.bytes().take(4).all(bar) || body.bytes().rev().take(4).all(bar))
    {
        Some("section-banner")
    } else if has_w("todo|fixme|hack|xxx") && !has_issue_ref(&body) {
        Some("unlinked-todo")
    } else if has_w(EXCUSES) {
        Some("constraint-excuse")
    } else if is_line && narr {
        Some("narrating-comment")
    } else if is_line
        && CODE_KW.split('|').any(sw)
        && (body.contains(['=', '(', '{', ';']) || body.contains("=>"))
    {
        Some("commented-out-code")
    } else {
        None
    }
}

fn has_issue_ref(body: &str) -> bool {
    let (lower, b) = (body.to_ascii_lowercase(), body.as_bytes());
    let lb = lower.as_bytes();
    lower.contains("http://")
        || lower.contains("https://")
        || body
            .split('§')
            .skip(1)
            .any(|s| s.bytes().next().is_some_and(|c| c.is_ascii_digit()))
        || b.windows(2).any(|w| w[0] == b'#' && w[1].is_ascii_digit())
        || ["rfc", "adr", "spec"].iter().any(|tag| {
            lower.match_indices(tag).any(|(idx, _)| {
                let c = idx + tag.len();
                let sep = usize::from(
                    lb.get(c)
                        .is_some_and(|x| *x == b'-' || x.is_ascii_whitespace()),
                );
                is_word_start(lb, idx) && lb.get(c + sep).is_some_and(u8::is_ascii_digit)
            })
        })
}
