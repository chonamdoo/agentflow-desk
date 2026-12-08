use std::collections::{BTreeMap, BTreeSet};

use crate::Violation;
use crate::lexer::LexedFile;
use crate::repo_guards::ts_tok::{
    JsTok, TokKind, decl_rhs_range, eval_static_str, is_plain_template, is_template_closing,
    matching_close, scan_import_from, split_top_level, strip_outer_parens, tok_dot, tok_ident,
    tok_punct,
};
use crate::repo_guards::{RepoGuardRule as R, RepoGuardRules};

pub(crate) type VarMap = BTreeMap<String, Vec<(usize, usize)>>;

const PROCESS_MODS: &str = "child_process|node:child_process|cross-spawn";
const CORE_APPS: &str = "apps/server|apps/runner|apps/cli|apps/desktop|apps/web";

pub(crate) fn app_rel(rel: &str) -> &str {
    rel.strip_prefix("app/").unwrap_or(rel)
}

pub(crate) fn has_item(list: &str, s: &str) -> bool {
    list.split('|').any(|x| x == s)
}

fn has_boundary_prefix(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn has_segment_seq(path: &str, seq: &str) -> bool {
    let mut start = 0usize;
    while let Some(pos) = path[start..].find(seq) {
        let idx = start + pos;
        let left_ok = idx == 0 || path.as_bytes()[idx - 1] == b'/';
        let end = idx + seq.len();
        let right_ok = end == path.len() || path.as_bytes()[end] == b'/';
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn posix_dirname(rel: &str) -> &str {
    match rel.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((dir, _)) => dir,
        None => ".",
    }
}

fn posix_join_normalize(dir: &str, spec: &str) -> String {
    let joined = if dir == "." {
        spec.to_string()
    } else if dir == "/" {
        format!("/{spec}")
    } else {
        format!("{dir}/{spec}")
    };
    let abs = joined.starts_with('/');
    let trailing_slash = joined.ends_with('/') && joined.len() > 1;
    let mut stack: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if stack.last().is_some_and(|top| *top != "..") {
                stack.pop();
            } else if !abs {
                stack.push("..");
            }
        } else {
            stack.push(seg);
        }
    }
    if stack.is_empty() {
        return if abs { "/".into() } else { ".".into() };
    }
    let mut out = if abs {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    };
    if trailing_slash {
        out.push('/');
    }
    out
}

pub(crate) fn is_single_core_scoped(local_rel: &str) -> bool {
    local_rel.starts_with("apps/")
        || local_rel.starts_with("packages/")
        || local_rel.starts_with("extensions/")
}

pub(crate) fn is_bots_path(local_rel: &str) -> bool {
    local_rel.starts_with("bots/") || local_rel.contains("/bots/")
}

pub(crate) fn is_af_delegation_bots_path(local_rel: &str) -> bool {
    local_rel.starts_with("bots/af-delegation/") || local_rel.contains("/bots/af-delegation/")
}

pub(crate) fn is_extension_path(local_rel: &str) -> bool {
    local_rel.starts_with("extensions/")
}

pub(crate) fn is_process_module_specifier(spec: &str) -> bool {
    has_item(PROCESS_MODS, spec) || spec == "execa" || spec.starts_with("execa/")
}

pub(crate) fn specifier_targets_af_module(specifier: &str, local_rel: &str) -> bool {
    let trimmed = specifier.trim().replace('\\', "/");
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "@codeden/server/af-bootstrap"
        || has_boundary_prefix(&trimmed, "@codeden/server/af")
        || has_boundary_prefix(&trimmed, "apps/server/src/af")
    {
        return true;
    }
    let after_alias = trimmed.strip_prefix(['@', '~', '#']).unwrap_or(&trimmed);
    let after_slash = after_alias.strip_prefix('/').unwrap_or(after_alias);
    if has_boundary_prefix(after_slash, "src/af") {
        return true;
    }
    if trimmed
        .strip_prefix(['@', '~', '#'])
        .is_some_and(|rest| has_boundary_prefix(rest, "/af"))
    {
        return true;
    }
    if trimmed.starts_with('.') {
        let resolved = posix_join_normalize(posix_dirname(local_rel), &trimmed);
        if (has_segment_seq(&resolved, "src/af") || has_segment_seq(&resolved, "af"))
            && !has_segment_seq(&resolved, "bots/af-delegation")
        {
            return true;
        }
    }
    false
}

pub(crate) fn specifier_forbidden_in_extension(specifier: &str, local_rel: &str) -> bool {
    let trimmed = specifier.trim().replace('\\', "/");
    if trimmed.is_empty() {
        return false;
    }
    if is_process_module_specifier(&trimmed) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "sqlite"
        || lower == "node:sqlite"
        || has_boundary_prefix(&lower, "@codeden/server")
        || CORE_APPS.split('|').any(|p| has_segment_seq(&lower, p))
        || specifier_targets_af_module(&trimmed, local_rel)
    {
        return true;
    }
    if trimmed.starts_with('.') {
        let resolved = posix_join_normalize(posix_dirname(local_rel), &trimmed);
        if !resolved.starts_with("extensions/") {
            return true;
        }
    }
    false
}

pub(crate) fn collect_var_rhs_map(t: &[JsTok]) -> VarMap {
    let mut map: VarMap = BTreeMap::new();
    for i in 0..t.len() {
        if !tok_ident(t, i).is_some_and(|k| has_item("const|let|var", k)) {
            continue;
        }
        if i > 0 && tok_dot(t, i - 1) {
            continue;
        }
        let mut cur = i + 1;
        while cur < t.len() {
            let after = if let Some(n) = tok_ident(t, cur) {
                let Some(rng) = decl_rhs_range(t, cur + 1) else {
                    break;
                };
                map.entry(n.into()).or_default().push(rng);
                rng.1
            } else if tok_punct(t, cur, b'{') || tok_punct(t, cur, b'[') {
                let Some(cl) = matching_close(t, cur) else {
                    break;
                };
                let Some((_, end)) = decl_rhs_range(t, cl + 1) else {
                    break;
                };
                end
            } else {
                break;
            };
            if tok_punct(t, after, b',') {
                cur = after + 1;
            } else {
                break;
            }
        }
    }
    map
}

pub(crate) fn collect_require_names(t: &[JsTok]) -> BTreeSet<String> {
    let mut names = BTreeSet::from(["require".to_string()]);
    for i in 0..t.len() {
        if tok_ident(t, i).is_some_and(|k| has_item("const|let|var", k))
            && let Some(n) = tok_ident(t, i + 1)
            && let Some((rs, re)) = decl_rhs_range(t, i + 2)
            && is_create_require_call(strip_outer_parens(&t[rs..re]))
        {
            names.insert(n.into());
        }
    }
    names
}

pub(crate) fn is_create_require_call(rhs: &[JsTok]) -> bool {
    let inner = strip_outer_parens(rhs);
    if inner.len() < 3 {
        return false;
    }
    let open = if tok_ident(inner, 0) == Some("createRequire") && tok_punct(inner, 1, b'(') {
        Some(1)
    } else if tok_ident(inner, 0).is_some()
        && tok_dot(inner, 1)
        && tok_ident(inner, 2) == Some("createRequire")
        && tok_punct(inner, 3, b'(')
    {
        Some(3)
    } else {
        None
    };
    open.and_then(|o| matching_close(inner, o))
        .is_some_and(|c| c + 1 == inner.len())
}

fn preceded_by_backtick(tok: &JsTok, src: &str) -> bool {
    tok.offset > 0 && src.as_bytes().get(tok.offset - 1) == Some(&b'`')
}

fn followed_by_backtick(tok: &JsTok, src: &str) -> bool {
    src.as_bytes().get(tok.end) == Some(&b'`')
}

type TemplateParts<'a> = Vec<(&'a str, Option<&'a [JsTok]>)>;

fn scan_template_parts<'a>(sl: &'a [JsTok], src: &str) -> Option<(TemplateParts<'a>, usize)> {
    let first = sl.first()?;
    if !preceded_by_backtick(first, src) {
        return None;
    }
    let (mut cur_text, mut idx) = match &first.kind {
        TokKind::Template(text) => {
            if is_template_closing(first, src) {
                return Some((vec![(text.as_str(), None)], 1));
            }
            (text.as_str(), 1)
        }
        TokKind::Ident(s) if s == "$" && tok_punct(sl, 1, b'{') => ("", 0),
        _ => return None,
    };

    let mut parts = Vec::new();
    loop {
        if tok_ident(sl, idx) != Some("$") || !tok_punct(sl, idx + 1, b'{') {
            return None;
        }
        let close = matching_close(sl, idx + 1)?;
        parts.push((cur_text, Some(&sl[idx + 2..close])));
        let next = close + 1;
        if let Some(ntok) = sl.get(next)
            && let TokKind::Template(ntext) = &ntok.kind
        {
            if is_template_closing(ntok, src) {
                parts.push((ntext.as_str(), None));
                return Some((parts, next + 1));
            }
            cur_text = ntext.as_str();
            idx = next + 1;
            continue;
        }
        if tok_ident(sl, next) == Some("$") && tok_punct(sl, next + 1, b'{') {
            cur_text = "";
            idx = next;
            continue;
        }
        if followed_by_backtick(&sl[close], src) {
            return Some((parts, next));
        }
        return None;
    }
}

fn lookup_var_rhs<'a>(
    cv: &'a VarMap,
    name: &str,
    at: usize,
    all: &'a [JsTok],
) -> Option<(usize, &'a [JsTok])> {
    let rs = cv.get(name)?;
    let &(s, e) = rs
        .iter()
        .rev()
        .find(|(s, _)| *s < at)
        .or_else(|| rs.last())?;
    all.get(s..e).map(|sl| (s, sl))
}

pub(crate) fn eval_static_str_ctx(
    sl: &[JsTok],
    at: usize,
    all: &[JsTok],
    cv: &VarMap,
    src: &str,
    depth: usize,
) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let s = strip_outer_parens(sl);
    if let Some(v) = eval_static_str(s, src) {
        return Some(v);
    }
    let mut d = 0usize;
    for (i, t) in s.iter().enumerate() {
        match &t.kind {
            TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') => d = d.saturating_sub(1),
            TokKind::Punct(b'+') if d == 0 => {
                let left = eval_static_str_ctx(&s[..i], at, all, cv, src, depth + 1)?;
                let right = eval_static_str_ctx(&s[i + 1..], at, all, cv, src, depth + 1)?;
                return Some(left + &right);
            }
            TokKind::Ident(k) if d == 0 && (k == "as" || k == "satisfies") => {
                return eval_static_str_ctx(&s[..i], at, all, cv, src, depth + 1);
            }
            _ => {}
        }
    }
    if let [tok] = s
        && let TokKind::Ident(name) = &tok.kind
        && let Some((decl_at, rhs)) = lookup_var_rhs(cv, name, at, all)
    {
        return eval_static_str_ctx(rhs, decl_at, all, cv, src, depth + 1);
    }
    if let Some((parts, used)) = scan_template_parts(s, src)
        && used == s.len()
    {
        let mut acc = String::new();
        for (text, expr_opt) in parts {
            acc.push_str(text);
            if let Some(expr) = expr_opt {
                acc.push_str(&eval_static_str_ctx(expr, at, all, cv, src, depth + 1)?);
            }
        }
        return Some(acc);
    }
    if tok_punct(s, 0, b'[')
        && let Some(arr_close) = matching_close(s, 0)
        && tok_dot(s, arr_close + 1)
        && tok_ident(s, arr_close + 2) == Some("join")
        && tok_punct(s, arr_close + 3, b'(')
        && matching_close(s, arr_close + 3) == Some(s.len() - 1)
    {
        let sep_args = split_top_level(&s[arr_close + 4..s.len() - 1], b',');
        let sep = if sep_args.is_empty() {
            ",".to_string()
        } else {
            eval_static_str_ctx(sep_args[0], at, all, cv, src, depth + 1).unwrap_or_default()
        };
        let mut vals = Vec::new();
        for el in split_top_level(&s[1..arr_close], b',') {
            if el.is_empty() {
                continue;
            }
            vals.push(eval_static_str_ctx(el, at, all, cv, src, depth + 1)?);
        }
        return Some(vals.join(&sep));
    }
    if tok_ident(s, 0) == Some("new")
        && tok_ident(s, 1) == Some("URL")
        && tok_punct(s, 2, b'(')
        && matching_close(s, 2) == Some(s.len() - 1)
        && let Some(arg0) = split_top_level(&s[3..s.len() - 1], b',').into_iter().next()
    {
        return eval_static_str_ctx(arg0, at, all, cv, src, depth + 1);
    }
    None
}

pub(crate) fn collect_expr_fragments(
    sl: &[JsTok],
    at: usize,
    all: &[JsTok],
    cv: &VarMap,
    src: &str,
    out: &mut Vec<String>,
    depth: usize,
) {
    if depth > 6 {
        return;
    }
    if let Some(evaluated) = eval_static_str_ctx(sl, at, all, cv, src, depth) {
        if !evaluated.is_empty() {
            out.push(evaluated);
        }
        return;
    }
    let mut i = 0usize;
    while i < sl.len() {
        let tok = &sl[i];
        if let Some((parts, used)) = scan_template_parts(&sl[i..], src) {
            let mut combined = String::new();
            for (text, expr_opt) in parts {
                if !text.is_empty() {
                    out.push(text.to_string());
                    combined.push_str(text);
                }
                if let Some(expr) = expr_opt {
                    collect_expr_fragments(expr, at, all, cv, src, out, depth + 1);
                }
            }
            if !combined.is_empty() {
                out.push(combined);
            }
            i += used;
            continue;
        }
        match &tok.kind {
            TokKind::Str(s) => {
                if !s.is_empty() {
                    out.push(s.clone());
                }
                i += 1;
            }
            TokKind::Template(s) => {
                if is_plain_template(tok, src) || !s.is_empty() {
                    if !s.is_empty() {
                        out.push(s.clone());
                    }
                    i += 1;
                } else {
                    i += 1;
                }
            }
            TokKind::Ident(n) if i == 0 || !tok_dot(sl, i - 1) => {
                if let Some((decl_at, rhs)) = lookup_var_rhs(cv, n, at, all) {
                    collect_expr_fragments(rhs, decl_at, all, cv, src, out, depth + 1);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
}

pub(crate) fn scan_single_core_imports(
    rel: &str,
    lex: &LexedFile,
    t: &[JsTok],
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) {
    let local = app_rel(rel);
    let check_bots = rules.is_enabled(R::NoDirectAfImportInBots)
        && is_single_core_scoped(local)
        && is_bots_path(local)
        && !is_af_delegation_bots_path(local);
    let check_ext = rules.is_enabled(R::NoExtensionProcessOrCoreImport) && is_extension_path(local);
    if !check_bots && !check_ext {
        return;
    }

    let src = &lex.normalized_source;
    let consts = collect_var_rhs_map(t);
    let require_names = collect_require_names(t);

    let mut check_frags = |off: usize, frags: &[String]| {
        if check_bots
            && let Some(hit) = frags.iter().find(|f| specifier_targets_af_module(f, local))
        {
            out.push(Violation {
                rule: R::NoDirectAfImportInBots.as_str(),
                path: rel.into(),
                line: lex.line_of_offset(off),
                message: format!("forbidden direct af import in bots via {hit}"),
            });
        }
        if check_ext
            && let Some(hit) = frags
                .iter()
                .find(|f| specifier_forbidden_in_extension(f, local))
        {
            out.push(Violation {
                rule: R::NoExtensionProcessOrCoreImport.as_str(),
                path: rel.into(),
                line: lex.line_of_offset(off),
                message: format!("forbidden process or core import in extension via {hit}"),
            });
        }
    };

    let mut i = 0usize;
    while i < t.len() {
        let prev_dot = i > 0 && tok_dot(t, i - 1);
        let id = (!prev_dot).then(|| tok_ident(t, i)).flatten();

        let call_open = if tok_punct(t, i + 1, b'(') {
            Some(i + 1)
        } else if id.is_some()
            && t.get(i + 1).is_some_and(|x| x.kind == TokKind::OptChain)
            && tok_punct(t, i + 2, b'(')
        {
            Some(i + 2)
        } else {
            None
        };

        let is_dyn_loader = id.is_some_and(|name| {
            name == "import"
                || (require_names.contains(name)
                    && (i == 0 || tok_ident(t, i - 1) != Some("function")))
        });

        if is_dyn_loader
            && let Some(open) = call_open
            && let Some(close) = matching_close(t, open)
            && !tok_punct(t, close + 1, b'{')
            && !tok_punct(t, close + 1, b':')
        {
            if let Some(arg0) = split_top_level(&t[open + 1..close], b',')
                .into_iter()
                .next()
            {
                let mut frags = Vec::new();
                collect_expr_fragments(arg0, i, t, &consts, src, &mut frags, 0);
                check_frags(t[i].offset, &frags);
            }
            i = open + 1;
            continue;
        }

        if prev_dot
            && tok_ident(t, i) == Some("getBuiltinModule")
            && tok_punct(t, i + 1, b'(')
            && let Some(close) = matching_close(t, i + 1)
            && let Some(arg0) = split_top_level(&t[i + 2..close], b',').into_iter().next()
        {
            let mut frags = Vec::new();
            collect_expr_fragments(arg0, i, t, &consts, src, &mut frags, 0);
            check_frags(t[i].offset, &frags);
            i += 2;
            continue;
        }

        if id == Some("createRequire")
            && tok_punct(t, i + 1, b'(')
            && let Some(c1) = matching_close(t, i + 1)
            && tok_punct(t, c1 + 1, b'(')
            && let Some(c2) = matching_close(t, c1 + 1)
            && let Some(arg0) = split_top_level(&t[c1 + 2..c2], b',').into_iter().next()
        {
            let mut frags = Vec::new();
            collect_expr_fragments(arg0, i, t, &consts, src, &mut frags, 0);
            check_frags(t[i].offset, &frags);
            i = c1 + 2;
            continue;
        }

        if id == Some("import")
            && let Some(TokKind::Str(spec)) = t.get(i + 1).map(|x| &x.kind)
        {
            check_frags(t[i].offset, std::slice::from_ref(spec));
            i += 2;
            continue;
        }

        if matches!(id, Some("import" | "export"))
            && let Some((end, spec)) = scan_import_from(t, i)
        {
            check_frags(t[i].offset, &[spec]);
            i = end + 1;
            continue;
        }

        i += 1;
    }
}
