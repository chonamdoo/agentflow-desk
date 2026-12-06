#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokKind {
    Ident(String),
    Str(String),
    Template,
    Regex,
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

pub fn tokenize_js(code_only: &str, code_no_strings: &str) -> Vec<JsTok> {
    let (bytes, nbytes) = (code_only.as_bytes(), code_no_strings.as_bytes());
    let (mut out, mut i) = (Vec::new(), 0usize);
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let kind = if b == b'/' && nbytes.get(i) == Some(&b' ') {
            while i < bytes.len() && nbytes.get(i) == Some(&b' ') && bytes[i] != b'\n' {
                i += 1;
            }
            TokKind::Regex
        } else if b == b'"' || b == b'\'' {
            let (s, next) = read_quoted(code_only, i, b);
            i = next;
            TokKind::Str(s)
        } else if b == b'`' {
            i = skip_template(bytes, i);
            TokKind::Template
        } else if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            TokKind::Ident(code_only[start..i].to_string())
        } else if b == b'?'
            && bytes.get(i + 1) == Some(&b'.')
            && !bytes.get(i + 2).is_some_and(u8::is_ascii_digit)
        {
            i += 2;
            TokKind::OptChain
        } else if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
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

fn read_quoted(src: &str, start: usize, quote: u8) -> (String, usize) {
    let bytes = src.as_bytes();
    let (mut i, mut out) = (start + 1, String::new());
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let ch = match bytes[i + 1] {
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                other => other as char,
            };
            out.push(ch);
            i += 2;
        } else if bytes[i] == quote {
            return (out, i + 1);
        } else {
            let ch = src[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, bytes.len())
}

fn skip_template(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    let mut interp_depth = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
        } else if interp_depth == 0 && bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            interp_depth = 1;
            i += 2;
        } else if interp_depth > 0 {
            match bytes[i] {
                b'{' => interp_depth += 1,
                b'}' => interp_depth -= 1,
                _ => {}
            }
            i += 1;
        } else if bytes[i] == b'`' {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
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
