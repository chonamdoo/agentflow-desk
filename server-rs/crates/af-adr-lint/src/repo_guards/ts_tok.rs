use crate::lexer::LexedFile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokKind {
    Ident(String),
    Str(String),
    Num(String),
    Template,
    OptChain,
    Arrow,
    Punct(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsTok {
    pub offset: usize,
    pub end: usize,
    pub kind: TokKind,
}

pub fn tokenize_js(lex: &LexedFile) -> Vec<JsTok> {
    let nbytes = lex.code_no_strings.as_bytes();
    let mut out = Vec::new();
    let mut str_idx = 0usize;
    let mut i = 0usize;
    while i < nbytes.len() {
        let b = nbytes[i];
        if b.is_ascii_whitespace() {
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
                    TokKind::Template
                };
                i = lit.end_byte.max(i + 1);
                str_idx += 1;
                out.push(JsTok {
                    offset: start,
                    end: i,
                    kind,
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
        });
    }
    out
}

fn decode_js_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(esc) = chars.next()
        {
            match esc {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    out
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
