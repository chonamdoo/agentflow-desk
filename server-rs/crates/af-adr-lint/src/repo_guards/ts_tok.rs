use std::collections::{BTreeMap, BTreeSet};

use crate::lexer::LexedFile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokKind {
    Ident(String),
    Str(String),
    Num(String),
    Template(String),
    OptChain,
    Arrow,
    Punct(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsTok {
    pub offset: usize,
    pub end: usize,
    pub kind: TokKind,
    pub nl: bool,
}

pub fn tokenize_js(lex: &LexedFile) -> Vec<JsTok> {
    let nbytes = lex.code_no_strings.as_bytes();
    let mut out = Vec::new();
    let mut str_idx = 0usize;
    let mut i = 0usize;
    let mut nl = false;
    while i < nbytes.len() {
        let b = nbytes[i];
        if b.is_ascii_whitespace() {
            if b == b'\n' {
                nl = true;
            }
            i += 1;
            continue;
        }
        let start = i;
        if b == b'"' {
            while str_idx < lex.strings.len() && lex.strings[str_idx].start_byte < i {
                str_idx += 1;
            }
            if let Some(lit) = lex.strings.get(str_idx)
                && lit.start_byte == i
            {
                let first = lit.raw.as_bytes().first().copied();
                let is_quoted = matches!(first, Some(b'"' | b'\''))
                    && (lit.raw.len() == lit.value.len() + 2
                        || (lit.raw.len() == lit.value.len() + 1 && !lit.raw.ends_with('`')));
                let kind = if is_quoted {
                    TokKind::Str(decode_js_quoted(&lit.value))
                } else {
                    TokKind::Template(decode_js_quoted(&lit.value))
                };
                i = lit.end_byte.max(i + 1);
                str_idx += 1;
                out.push(JsTok {
                    offset: start,
                    end: i,
                    kind,
                    nl: std::mem::take(&mut nl),
                });
                continue;
            }
        }
        let kind = if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            i += 1;
            while i < nbytes.len()
                && (nbytes[i].is_ascii_alphanumeric() || nbytes[i] == b'_' || nbytes[i] == b'$')
            {
                i += 1;
            }
            TokKind::Ident(lex.code_no_strings[start..i].to_string())
        } else if b.is_ascii_digit() {
            i += 1;
            while i < nbytes.len()
                && (nbytes[i].is_ascii_alphanumeric() || nbytes[i] == b'_' || nbytes[i] == b'$')
            {
                i += 1;
            }
            TokKind::Num(lex.code_no_strings[start..i].to_string())
        } else if b == b'?'
            && nbytes.get(i + 1) == Some(&b'.')
            && !nbytes.get(i + 2).is_some_and(u8::is_ascii_digit)
        {
            i += 2;
            TokKind::OptChain
        } else if b == b'=' && nbytes.get(i + 1) == Some(&b'>') {
            i += 2;
            TokKind::Arrow
        } else {
            i += 1;
            TokKind::Punct(b)
        };
        out.push(JsTok {
            offset: start,
            end: i,
            kind,
            nl: std::mem::take(&mut nl),
        });
    }
    out
}

fn decode_hex_n<I: Iterator<Item = char>>(
    chars: &mut std::iter::Peekable<I>,
    n: usize,
) -> Option<char> {
    let mut hex = String::with_capacity(n);
    for _ in 0..n {
        if !chars.peek().is_some_and(char::is_ascii_hexdigit) {
            return None;
        }
        hex.push(chars.next()?);
    }
    u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
}

pub(crate) fn decode_quoted_escapes(value: &str, is_rust: bool) -> String {
    let (mut out, mut chars) = (String::with_capacity(value.len()), value.chars().peekable());
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else { break };
        match esc {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' | '"' | '\'' => out.push(esc),
            'b' if !is_rust => out.push('\u{0008}'),
            'f' if !is_rust => out.push('\u{000C}'),
            'v' if !is_rust => out.push('\u{000B}'),
            '\n' | '\r' => {
                if esc == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if is_rust {
                    while chars
                        .peek()
                        .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
                    {
                        chars.next();
                    }
                }
            }
            'x' => {
                if let Some(c) = decode_hex_n(&mut chars, 2) {
                    out.push(c);
                } else {
                    if is_rust {
                        out.push('\\');
                    }
                    out.push('x');
                }
            }
            'u' if chars.peek() == Some(&'{') => {
                chars.next();
                let hex: String = chars
                    .by_ref()
                    .take_while(|&c| c != '}')
                    .filter(|&c| !is_rust || c != '_')
                    .collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            'u' if !is_rust => {
                if let Some(c) = decode_hex_n(&mut chars, 4) {
                    out.push(c);
                } else {
                    out.push('u');
                }
            }
            other => {
                if is_rust {
                    out.push('\\');
                }
                out.push(other);
            }
        }
    }
    out
}

fn decode_js_quoted(value: &str) -> String {
    decode_quoted_escapes(value, false)
}

pub fn matching_close(toks: &[JsTok], open: usize) -> Option<usize> {
    let (ob, cb) = match toks.get(open)?.kind {
        TokKind::Punct(b'(') => (b'(', b')'),
        TokKind::Punct(b'{') => (b'{', b'}'),
        TokKind::Punct(b'[') => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 1usize;
    for (idx, tok) in toks.iter().enumerate().skip(open + 1) {
        if tok.kind == TokKind::Punct(ob) {
            depth += 1;
        } else if tok.kind == TokKind::Punct(cb) {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

pub fn is_ident_tok(tok: Option<&JsTok>, expected: &str) -> bool {
    matches!(tok.map(|t| &t.kind), Some(TokKind::Ident(s)) if s == expected)
}

pub fn tok_ident(toks: &[JsTok], i: usize) -> Option<&str> {
    toks.get(i).and_then(|t| match &t.kind {
        TokKind::Ident(s) => Some(s.as_str()),
        _ => None,
    })
}

pub fn tok_punct(toks: &[JsTok], i: usize, b: u8) -> bool {
    toks.get(i).is_some_and(|t| t.kind == TokKind::Punct(b))
}

pub fn tok_dot(toks: &[JsTok], i: usize) -> bool {
    toks.get(i)
        .is_some_and(|t| matches!(t.kind, TokKind::Punct(b'.') | TokKind::OptChain))
}

pub fn matching_open(toks: &[JsTok], close: usize) -> Option<usize> {
    let (ob, cb) = match toks.get(close)?.kind {
        TokKind::Punct(b')') => (b'(', b')'),
        TokKind::Punct(b'}') => (b'{', b'}'),
        TokKind::Punct(b']') => (b'[', b']'),
        _ => return None,
    };
    let mut d = 1usize;
    for i in (0..close).rev() {
        d = match toks[i].kind {
            TokKind::Punct(c) if c == cb => d + 1,
            TokKind::Punct(c) if c == ob => d - 1,
            _ => d,
        };
        if d == 0 {
            return Some(i);
        }
    }
    None
}

fn has_unescaped_closing_backtick(tok: &JsTok, src: &str) -> bool {
    let b = src.as_bytes();
    let Some(last) = tok.end.checked_sub(1) else {
        return false;
    };
    if last < tok.offset || b.get(last) != Some(&b'`') {
        return false;
    }
    let mut backslashes = 0usize;
    let mut k = last;
    while k > tok.offset && b[k - 1] == b'\\' {
        backslashes += 1;
        k -= 1;
    }
    backslashes.is_multiple_of(2)
}

pub fn is_template_closing(tok: &JsTok, src: &str) -> bool {
    has_unescaped_closing_backtick(tok, src)
}

pub fn is_plain_template(tok: &JsTok, src: &str) -> bool {
    matches!(tok.kind, TokKind::Template(_))
        && tok.offset > 0
        && src.as_bytes().get(tok.offset - 1) == Some(&b'`')
        && has_unescaped_closing_backtick(tok, src)
}

pub fn split_top_level(slice: &[JsTok], delim: u8) -> Vec<&[JsTok]> {
    let (mut out, mut start, mut d) = (Vec::new(), 0usize, 0usize);
    for (i, t) in slice.iter().enumerate() {
        match t.kind {
            TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') => d = d.saturating_sub(1),
            TokKind::Punct(c) if c == delim && d == 0 => {
                out.push(&slice[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < slice.len() {
        out.push(&slice[start..]);
    }
    out
}

fn strip_outer_type_cast(s: &[JsTok]) -> Option<&[JsTok]> {
    let mut d = 0usize;
    for (i, t) in s.iter().enumerate() {
        match &t.kind {
            TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') => d = d.saturating_sub(1),
            TokKind::Ident(k) if d == 0 && i > 0 && (k == "as" || k == "satisfies") => {
                let mut td = 0usize;
                for j in i + 1..s.len() {
                    match &s[j].kind {
                        TokKind::Punct(b'(' | b'{' | b'[' | b'<') => td += 1,
                        TokKind::Punct(b')' | b'}' | b']' | b'>') => td = td.saturating_sub(1),
                        TokKind::Punct(b'&' | b'|')
                            if td == 0 && s.get(j + 1).is_some_and(|n| n.kind == s[j].kind) =>
                        {
                            return None;
                        }
                        TokKind::Punct(
                            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'?' | b',' | b';',
                        ) if td == 0 => return None,
                        _ => {}
                    }
                }
                return (i + 1 < s.len()).then_some(&s[..i]);
            }
            TokKind::Punct(
                b'&' | b'|' | b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'?' | b':'
                | b',' | b';',
            ) if d == 0 => return None,
            _ => {}
        }
    }
    None
}

pub fn strip_outer_parens(mut s: &[JsTok]) -> &[JsTok] {
    loop {
        if s.len() >= 2 && tok_punct(s, 0, b'(') && matching_close(s, 0) == Some(s.len() - 1) {
            s = &s[1..s.len() - 1];
        } else if s.last().is_some_and(|t| t.kind == TokKind::Punct(b'!')) {
            s = &s[..s.len() - 1];
        } else if let Some(inner) = strip_outer_type_cast(s) {
            s = inner;
        } else {
            return s;
        }
    }
}

pub fn eval_static_str(slice: &[JsTok], src: &str) -> Option<String> {
    let (s, mut d) = (strip_outer_parens(slice), 0usize);
    for (i, t) in s.iter().enumerate() {
        match &t.kind {
            TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') => d = d.saturating_sub(1),
            TokKind::Punct(b'+') if d == 0 => {
                return Some(eval_static_str(&s[..i], src)? + &eval_static_str(&s[i + 1..], src)?);
            }
            TokKind::Ident(k) if d == 0 && (k == "as" || k == "satisfies") => {
                return eval_static_str(&s[..i], src);
            }
            _ => {}
        }
    }
    match s {
        [t] => match &t.kind {
            TokKind::Str(v) => Some(v.clone()),
            TokKind::Template(v) if is_plain_template(t, src) => Some(v.clone()),
            _ => None,
        },
        _ => None,
    }
}

pub fn decl_rhs_range(toks: &[JsTok], after_pat: usize) -> Option<(usize, usize)> {
    let scan_from = if tok_punct(toks, after_pat, b'=') {
        after_pat
    } else if tok_punct(toks, after_pat, b':') {
        after_pat + 1
    } else if tok_punct(toks, after_pat, b'!') && tok_punct(toks, after_pat + 1, b':') {
        after_pat + 2
    } else {
        return None;
    };
    let mut d = 0usize;
    for i in scan_from..toks.len() {
        if d == 0
            && i > scan_from
            && toks[i].nl
            && !matches!(
                toks[i].kind,
                TokKind::Punct(b'=' | b'|' | b'&' | b'.') | TokKind::Arrow
            )
            && !matches!(
                toks[i - 1].kind,
                TokKind::Punct(b':' | b'|' | b'&' | b'.' | b',') | TokKind::Arrow
            )
        {
            return None;
        }
        match &toks[i].kind {
            TokKind::Punct(b'(' | b'{' | b'[' | b'<') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') if d == 0 => return None,
            TokKind::Punct(b')' | b'}' | b']' | b'>') => d = d.saturating_sub(1),
            TokKind::Punct(b';' | b',') if d == 0 => return None,
            TokKind::Ident(s) if d == 0 && (s == "in" || s == "of") => return None,
            TokKind::Punct(b'=')
                if d == 0
                    && !tok_punct(toks, i + 1, b'=')
                    && toks.get(i + 1).map(|t| &t.kind) != Some(&TokKind::Arrow) =>
            {
                return Some((i + 1, find_expr_end(toks, i + 1)));
            }
            _ => {}
        }
    }
    None
}

fn is_asi_cont(prev: &JsTok, prev2: Option<&JsTok>, curr: &JsTok, next: Option<&JsTok>) -> bool {
    let prev_cont = match &prev.kind {
        TokKind::Punct(b'+' | b'-') => !prev2.is_some_and(|p| p.kind == prev.kind),
        TokKind::Punct(
            b'=' | b'*' | b'/' | b'%' | b'<' | b'&' | b'|' | b'^' | b'~' | b'?' | b':' | b'.'
            | b',',
        )
        | TokKind::OptChain
        | TokKind::Arrow => true,
        TokKind::Punct(b'>') => prev2.is_some_and(|p| p.kind == TokKind::Punct(b'>')),
        TokKind::Ident(s) => matches!(
            s.as_str(),
            "await"
                | "yield"
                | "typeof"
                | "void"
                | "delete"
                | "new"
                | "in"
                | "of"
                | "instanceof"
                | "as"
                | "satisfies"
                | "extends"
        ),
        _ => false,
    };
    let curr_cont = match &curr.kind {
        TokKind::Punct(b'+' | b'-') => !next.is_some_and(|n| n.kind == curr.kind),
        TokKind::Punct(b'.' | b'?' | b':' | b'*' | b'%' | b'&' | b'|' | b'^' | b'=')
        | TokKind::OptChain
        | TokKind::Arrow => true,
        TokKind::Ident(s) => matches!(s.as_str(), "as" | "satisfies" | "instanceof" | "in"),
        _ => false,
    };
    prev_cont || curr_cont
}

pub fn find_expr_end(toks: &[JsTok], start: usize) -> usize {
    let (mut d, kw) = (0usize, "const|let|var|export|import|function|class|return");
    for i in start..toks.len() {
        if d == 0
            && i > start
            && toks[i].nl
            && !is_asi_cont(
                &toks[i - 1],
                (i >= 2).then(|| &toks[i - 2]),
                &toks[i],
                toks.get(i + 1),
            )
        {
            return i;
        }
        match &toks[i].kind {
            TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') if d == 0 => return i,
            TokKind::Punct(b')' | b'}' | b']') => d -= 1,
            TokKind::Punct(b';' | b',') if d == 0 => return i,
            TokKind::Ident(s)
                if d == 0
                    && i > start
                    && kw.split('|').any(|k| k == s)
                    && !matches!(
                        toks[i - 1].kind,
                        TokKind::Punct(b'=' | b'+' | b',' | b'(' | b'[' | b':' | b'?' | b'.')
                            | TokKind::OptChain
                            | TokKind::Arrow
                    ) =>
            {
                return i;
            }
            _ => {}
        }
    }
    toks.len()
}

pub fn scan_import_from(toks: &[JsTok], idx: usize) -> Option<(usize, String)> {
    let mut d = 0usize;
    for j in idx + 1..toks.len() {
        match &toks[j].kind {
            TokKind::Punct(b'{') => d += 1,
            TokKind::Punct(b'}') => d = d.saturating_sub(1),
            TokKind::Punct(b';' | b'=' | b'(') if d == 0 => return None,
            TokKind::Ident(s) if d == 0 && s == "from" => {
                return match &toks.get(j + 1)?.kind {
                    TokKind::Str(p) => Some((j, p.clone())),
                    _ => None,
                };
            }
            TokKind::Ident(s) if d == 0 && (s == "import" || s == "export") => return None,
            _ => {}
        }
    }
    None
}

pub fn match_require_or_import(rhs: &[JsTok], src: &str) -> Option<String> {
    let r = strip_outer_parens(rhs);
    let r = strip_outer_parens(if tok_ident(r, 0) == Some("await") {
        &r[1..]
    } else {
        r
    });
    let open = if tok_punct(r, 1, b'(') {
        Some(1)
    } else if tok_ident(r, 0) == Some("require")
        && r.get(1).is_some_and(|x| x.kind == TokKind::OptChain)
        && tok_punct(r, 2, b'(')
    {
        Some(2)
    } else {
        None
    };
    let c = (matches!(tok_ident(r, 0), Some("require" | "import")) && open.is_some())
        .then(|| matching_close(r, open?))??;
    let open = open?;
    let ok = r.get(c + 1).is_none_or(|t| {
        matches!(&t.kind, TokKind::Ident(k) if k == "as" || k == "satisfies")
            || t.kind == TokKind::Punct(b'!')
    });
    ok.then(|| eval_static_str(&r[open + 1..c], src))?
}

pub fn for_each_js_import_spec(t: &[JsTok], src: &str, mut cb: impl FnMut(usize, &str)) {
    let mut i = 0usize;
    while i < t.len() {
        let id = (i == 0 || !tok_dot(t, i - 1))
            .then(|| tok_ident(t, i))
            .flatten();
        let call_open = if tok_punct(t, i + 1, b'(') {
            Some(i + 1)
        } else if id == Some("require")
            && t.get(i + 1).is_some_and(|x| x.kind == TokKind::OptChain)
            && tok_punct(t, i + 2, b'(')
        {
            Some(i + 2)
        } else {
            None
        };
        if matches!(id, Some("import" | "require"))
            && let Some(open) = call_open
        {
            if let Some(c) = matching_close(t, open)
                && let Some(arg0) = split_top_level(&t[open + 1..c], b',').into_iter().next()
                && let Some(s) = eval_static_str(arg0, src)
            {
                cb(t[i].offset, &s);
            }
            i = open + 1;
        } else if id == Some("import")
            && let Some(TokKind::Str(s)) = t.get(i + 1).map(|x| &x.kind)
        {
            cb(t[i].offset, s);
            i += 2;
        } else if matches!(id, Some("import" | "export"))
            && let Some((end, s)) = scan_import_from(t, i)
        {
            cb(t[i].offset, &s);
            i = end + 1;
        } else {
            i += 1;
        }
    }
}

fn push_named(inner: &[JsTok], imp: bool, calls: &mut BTreeMap<String, String>) {
    for it in split_top_level(inner, b',') {
        if !(it.is_empty() || imp && tok_ident(it, 0) == Some("type"))
            && let TokKind::Ident(orig) | TokKind::Str(orig) = &it[0].kind
        {
            let aliased =
                (imp && tok_ident(it, 1) == Some("as")) || (!imp && tok_punct(it, 1, b':'));
            let loc = if aliased {
                tok_ident(it, 2)
            } else {
                Some(orig.as_str())
            };
            if let Some(loc) = loc {
                calls.insert(loc.into(), orig.clone());
            }
        }
    }
}

pub fn collect_js_module_bindings(
    t: &[JsTok],
    src: &str,
    ok_spec: impl Fn(&str) -> bool,
    def_ns: impl Fn(&str) -> bool,
) -> (BTreeSet<String>, BTreeMap<String, String>) {
    let (mut ns, mut calls, mut defs, mut i) = (BTreeSet::new(), BTreeMap::new(), Vec::new(), 0);
    while i < t.len() {
        let id = tok_ident(t, i);
        if id == Some("import")
            && !tok_punct(t, i + 1, b'(')
            && let Some((end, spec)) = scan_import_from(t, i)
        {
            let cl = &t[i + 1..end];
            let is_ty = tok_ident(cl, 0) == Some("type")
                && (tok_ident(cl, 1).is_some() || tok_punct(cl, 1, b'{') || tok_punct(cl, 1, b'*'));
            if ok_spec(&spec) && !is_ty {
                if let Some(d) = tok_ident(cl, 0).filter(|&d| d != "type")
                    && (cl.len() == 1 || tok_punct(cl, 1, b','))
                {
                    defs.push((spec.clone(), d.to_string()));
                }
                for (k, x) in cl.iter().enumerate() {
                    if x.kind == TokKind::Punct(b'*')
                        && tok_ident(cl, k + 1) == Some("as")
                        && let Some(n) = tok_ident(cl, k + 2)
                    {
                        ns.insert(n.into());
                    } else if x.kind == TokKind::Punct(b'{')
                        && let Some(c) = matching_close(cl, k)
                    {
                        push_named(&cl[k + 1..c], true, &mut calls);
                    }
                }
            }
            i = end + 1;
            continue;
        }
        if matches!(id, Some("const" | "let" | "var" | "import")) {
            let pat = tok_ident(t, i + 1).map(|_| (None, i + 2)).or_else(|| {
                tok_punct(t, i + 1, b'{')
                    .then(|| matching_close(t, i + 1))
                    .flatten()
                    .map(|c| (Some(c), c + 1))
            });
            if let Some((bc, after)) = pat
                && let Some((rs, re)) = decl_rhs_range(t, after)
                && let Some(spec) = match_require_or_import(&t[rs..re], src).filter(|s| ok_spec(s))
            {
                if let Some(c) = bc {
                    push_named(&t[i + 2..c], false, &mut calls);
                } else if let Some(n) = tok_ident(t, i + 1) {
                    defs.push((spec, n.into()));
                }
            }
        }
        i += 1;
    }
    for (spec, n) in defs {
        if def_ns(&spec) {
            ns.insert(n);
        } else {
            calls.insert(n.clone(), n);
        }
    }
    (ns, calls)
}
