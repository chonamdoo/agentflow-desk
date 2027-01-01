//! POSIX shell words, not shell semantics (design §7.2, #203·#373).
//!
//! The judge needs only *where path text sits*: command words with their
//! static prefixes, assignment and `--flag=` values, redirection targets,
//! and the bodies of command substitutions (they run). Everything a shell
//! computes at run time (parameter expansion, globs, `~`) ends a word's
//! static prefix; such a word is judged by its prefix alone or not at all.
//! Reserved words count only as unquoted literal words in command position.
//! here-document bodies are stdin data and are skipped.
//!
//! The parser never panics and is bounded: nesting deeper than
//! [`MAX_DEPTH`] or an unterminated quote is a [`ParseError`] — the caller
//! treats that as "cannot judge", never as a block by itself.

/// Nesting limit for `$(…)`, backticks and `-c` scripts.
pub const MAX_DEPTH: usize = 48;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Unterminated,
    TooDeep,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Word {
    /// The source text of the word.
    pub raw: String,
    /// The static prefix: quote-removed text up to the first run-time part.
    pub value: String,
    /// The whole word is static.
    pub complete: bool,
    /// The word used quotes or backslashes somewhere.
    pub quoted: bool,
    /// Command substitutions inside the word (they execute).
    pub subs: Vec<Script>,
    /// A deliberately obfuscated construct the parser does not reproduce
    /// (a `$'…\0…'` NUL truncation): the judge treats it as undecidable.
    pub undecidable: bool,
}

impl Word {
    /// The word as an unquoted, fully static literal (a reserved word).
    pub fn bare(&self) -> Option<&str> {
        (self.complete && !self.quoted).then_some(self.value.as_str())
    }

    /// The static text when the whole word is static.
    pub fn text(&self) -> Option<&str> {
        self.complete.then_some(self.value.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectKind {
    /// `>`, `>>`, `>|`, `&>`, `&>>`, `<>`, `>&file`: the target is written.
    Write,
    /// `<`: the target is read.
    Read,
    /// `<<`, `<<-`: the target is a delimiter.
    HereDoc,
    /// `<<<`: the target is data.
    HereString,
    /// `>&N`, `<&N`, `>&-`: an fd, not a path.
    Dup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    pub kind: RedirectKind,
    pub target: Word,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    /// The values of `NAME=value` prefix assignments.
    pub assignments: Vec<Word>,
    /// Their names, in the same order.
    pub assignment_names: Vec<String>,
    /// Command name and arguments.
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
    /// Data words of a compound command (`for … in`, `case` subject,
    /// `[[ … ]]`): judged as path text, never as a command name.
    pub keyword: bool,
}

impl Command {
    fn is_empty(&self) -> bool {
        self.assignments.is_empty() && self.words.is_empty() && self.redirects.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Cmd(Command),
    /// A subshell scope opens (`(`): a `cd` inside does not leak out.
    Push,
    Pop,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script {
    pub items: Vec<Item>,
}

impl Script {
    /// Every command, nested scripts first-level only.
    pub fn commands(&self) -> impl Iterator<Item = &Command> {
        self.items.iter().filter_map(|item| match item {
            Item::Cmd(cmd) => Some(cmd),
            _ => None,
        })
    }
}

#[derive(Debug)]
enum Tok {
    Word(Word),
    Op(&'static str),
    Newline,
    End,
}

const OPS: [&str; 24] = [
    ";;&", "&>>", "<<<", "<<-", ";;", ";&", "&&", "||", "|&", "&>", ">>", ">&", ">|", "<<", "<>",
    "<&", ";", "&", "|", "(", ")", "<", ">", "\n",
];

fn is_op_char(c: char) -> bool {
    matches!(c, ';' | '&' | '|' | '(' | ')' | '<' | '>')
}

const RESERVED_SKIP: [&str; 13] = [
    "!", "{", "}", "then", "else", "elif", "do", "fi", "done", "if", "while", "until", "coproc",
];

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    depth: usize,
    heredocs: Vec<(String, bool)>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum CaseState {
    None,
    Subject,
    In,
    Patterns,
    Body,
}

impl<'a> Parser<'a> {
    fn peek(&self, off: usize) -> Option<char> {
        self.chars.get(self.pos + off).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(i, c)| self.peek(i) == Some(c))
    }

    fn skip_blank(&mut self) {
        loop {
            match self.peek(0) {
                // bash's blanks are space and tab only: `\r` is a word character.
                Some(' ' | '\t') => self.pos += 1,
                Some('\\') if self.peek(1) == Some('\n') => self.pos += 2,
                _ => return,
            }
        }
    }

    fn read_heredocs(&mut self) {
        for (delim, strip) in std::mem::take(&mut self.heredocs) {
            loop {
                if self.pos >= self.chars.len() {
                    return;
                }
                let start = self.pos;
                while self.pos < self.chars.len() && self.chars[self.pos] != '\n' {
                    self.pos += 1;
                }
                let mut line: String = self.chars[start..self.pos].iter().collect();
                if self.pos < self.chars.len() {
                    self.pos += 1;
                }
                if strip {
                    line = line.trim_start_matches('\t').to_owned();
                }
                if line == delim {
                    break;
                }
            }
        }
    }

    fn next_tok(&mut self) -> Result<Tok, ParseError> {
        self.skip_blank();
        let Some(c) = self.peek(0) else {
            return Ok(Tok::End);
        };
        if c == '\n' {
            self.pos += 1;
            self.read_heredocs();
            return Ok(Tok::Newline);
        }
        if c == '#' {
            while let Some(c) = self.peek(0) {
                if c == '\n' {
                    break;
                }
                self.pos += 1;
            }
            return self.next_tok();
        }
        // An IO number directly before a redirection operator.
        if c.is_ascii_digit() {
            let mut n = 0;
            while self.peek(n).is_some_and(|d| d.is_ascii_digit()) {
                n += 1;
            }
            if matches!(self.peek(n), Some('<' | '>')) {
                self.pos += n;
                return self.next_tok_op();
            }
        }
        if matches!(c, '<' | '>') && self.peek(1) == Some('(') {
            // `<(…)` / `>(…)`: a process substitution is a word whose body runs.
            let start = self.pos;
            self.pos += 2;
            let sub = self.sub_script()?;
            let raw: String = self.chars[start..self.pos.min(self.chars.len())]
                .iter()
                .collect();
            return Ok(Tok::Word(Word {
                raw,
                value: String::new(),
                complete: false,
                quoted: false,
                subs: vec![sub],
                undecidable: false,
            }));
        }
        if is_op_char(c) {
            return self.next_tok_op();
        }
        Ok(Tok::Word(self.word()?))
    }

    fn next_tok_op(&mut self) -> Result<Tok, ParseError> {
        for op in OPS {
            if self.starts_with(op) {
                self.pos += op.chars().count();
                return Ok(Tok::Op(op));
            }
        }
        // Unreachable for op chars; consume one char defensively.
        self.pos += 1;
        Ok(Tok::Op(";"))
    }

    fn sub_script(&mut self) -> Result<Script, ParseError> {
        if self.depth + 1 > MAX_DEPTH {
            return Err(ParseError::TooDeep);
        }
        self.depth += 1;
        let result = self.script(true);
        self.depth -= 1;
        result
    }

    fn parse_text(&self, text: &str) -> Result<Script, ParseError> {
        if self.depth + 1 > MAX_DEPTH {
            return Err(ParseError::TooDeep);
        }
        let chars: Vec<char> = text.chars().collect();
        let mut inner = Parser {
            chars: &chars,
            pos: 0,
            depth: self.depth + 1,
            heredocs: Vec::new(),
        };
        inner.script(false)
    }

    /// Skip `${…}` (after `${`), honouring quotes inside.
    fn skip_brace(&mut self) -> Result<(), ParseError> {
        let mut depth = 1;
        while let Some(c) = self.peek(0) {
            self.pos += 1;
            match c {
                '\\' => self.pos += 1,
                '\'' => self.skip_until('\'')?,
                '"' => {
                    let mut ignored = Word::default();
                    self.dquote(&mut ignored, &mut false)?;
                }
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Err(ParseError::Unterminated)
    }

    fn skip_until(&mut self, end: char) -> Result<(), ParseError> {
        while let Some(c) = self.peek(0) {
            self.pos += 1;
            if c == end {
                return Ok(());
            }
        }
        Err(ParseError::Unterminated)
    }

    fn skip_arith(&mut self) -> Result<(), ParseError> {
        // after `$((`
        let mut depth = 2;
        while let Some(c) = self.peek(0) {
            self.pos += 1;
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Err(ParseError::Unterminated)
    }

    fn backtick(&mut self, word: &mut Word) -> Result<(), ParseError> {
        let mut body = String::new();
        loop {
            match self.peek(0) {
                None => return Err(ParseError::Unterminated),
                Some('`') => {
                    self.pos += 1;
                    break;
                }
                Some('\\') => {
                    if let Some(n) = self.peek(1) {
                        if !matches!(n, '`' | '\\' | '$') {
                            body.push('\\');
                        }
                        body.push(n);
                    }
                    self.pos += 2;
                }
                Some(c) => {
                    body.push(c);
                    self.pos += 1;
                }
            }
        }
        word.subs.push(self.parse_text(&body)?);
        Ok(())
    }

    /// A `$` expansion (the cursor is on `$`). Returns whether it was static
    /// text (`$'…'` or a lone `$`) appended to `out`.
    fn dollar(
        &mut self,
        word: &mut Word,
        out: &mut String,
        dynamic: &mut bool,
    ) -> Result<(), ParseError> {
        self.pos += 1;
        match self.peek(0) {
            Some('\'') => {
                self.pos += 1;
                word.quoted = true;
                loop {
                    match self.peek(0) {
                        None => return Err(ParseError::Unterminated),
                        Some('\'') => {
                            self.pos += 1;
                            break;
                        }
                        Some('\\') => {
                            self.pos += 1;
                            match self.ansi_escape()? {
                                Some(decoded) if !*dynamic => out.push_str(&decoded),
                                Some(_) => {}
                                // A NUL escape (bash truncates the word here):
                                // do not reproduce it — the word is undecidable.
                                None => {
                                    word.undecidable = true;
                                    *dynamic = true;
                                }
                            }
                        }
                        Some(c) => {
                            if !*dynamic {
                                out.push(c);
                            }
                            self.pos += 1;
                        }
                    }
                }
            }
            Some('"') => {
                self.pos += 1;
                self.dquote_into(word, out, dynamic)?;
            }
            Some('(') if self.peek(1) == Some('(') => {
                self.pos += 2;
                self.skip_arith()?;
                *dynamic = true;
            }
            Some('(') => {
                self.pos += 1;
                let sub = self.sub_script()?;
                word.subs.push(sub);
                *dynamic = true;
            }
            Some('{') => {
                self.pos += 1;
                self.skip_brace()?;
                *dynamic = true;
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                while self
                    .peek(0)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    self.pos += 1;
                }
                *dynamic = true;
            }
            Some(c) if c.is_ascii_digit() || "@*#?$!-".contains(c) => {
                self.pos += 1;
                *dynamic = true;
            }
            _ => {
                if !*dynamic {
                    out.push('$');
                }
            }
        }
        Ok(())
    }

    /// One `$'…'` escape after its backslash, decoded as bash does.
    /// `Ok(None)` for a NUL escape (bash truncates the word there).
    fn ansi_escape(&mut self) -> Result<Option<String>, ParseError> {
        let Some(c) = self.peek(0) else {
            return Err(ParseError::Unterminated);
        };
        self.pos += 1;
        let hex = |p: &mut Self, max: usize| {
            let mut value: u32 = 0;
            let mut n = 0;
            while n < max
                && let Some(d) = p.peek(0).and_then(|c| c.to_digit(16))
            {
                value = value * 16 + d;
                p.pos += 1;
                n += 1;
            }
            (n > 0).then_some(value)
        };
        let simple = |c: char| -> String { c.to_string() };
        let decoded = match c {
            'a' => simple('\u{7}'),
            'b' => simple('\u{8}'),
            'e' | 'E' => simple('\u{1b}'),
            'f' => simple('\u{c}'),
            'n' => simple('\n'),
            'r' => simple('\r'),
            't' => simple('\t'),
            'v' => simple('\u{b}'),
            '\\' | '\'' | '"' | '?' => simple(c),
            '0'..='7' => {
                let mut value = c.to_digit(8).unwrap_or(0);
                let mut n = 1;
                while n < 3
                    && let Some(d) = self.peek(0).and_then(|c| c.to_digit(8))
                {
                    value = value * 8 + d;
                    self.pos += 1;
                    n += 1;
                }
                simple(char::from_u32(value & 0xff).unwrap_or('\u{fffd}'))
            }
            'x' => match hex(self, 2) {
                Some(v) => simple(char::from_u32(v).unwrap_or('\u{fffd}')),
                None => "\\x".to_owned(),
            },
            'u' | 'U' => match hex(self, if c == 'u' { 4 } else { 8 }) {
                Some(v) => simple(char::from_u32(v).unwrap_or('\u{fffd}')),
                None => format!("\\{c}"),
            },
            'c' => match self.peek(0) {
                Some(x) => {
                    self.pos += 1;
                    simple(char::from_u32(u32::from(x) & 0x1f).unwrap_or('\u{fffd}'))
                }
                None => return Err(ParseError::Unterminated),
            },
            other => format!("\\{other}"),
        };
        Ok((decoded != "\u{0}").then_some(decoded))
    }

    fn dquote(&mut self, word: &mut Word, dynamic: &mut bool) -> Result<(), ParseError> {
        let mut out = String::new();
        self.dquote_into(word, &mut out, dynamic)
    }

    /// Inside `"…"` (the opening quote consumed).
    fn dquote_into(
        &mut self,
        word: &mut Word,
        out: &mut String,
        dynamic: &mut bool,
    ) -> Result<(), ParseError> {
        word.quoted = true;
        loop {
            match self.peek(0) {
                None => return Err(ParseError::Unterminated),
                Some('"') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('\\') => {
                    match self.peek(1) {
                        Some('\n') => {}
                        Some(n) if matches!(n, '$' | '`' | '"' | '\\') => {
                            if !*dynamic {
                                out.push(n);
                            }
                        }
                        Some(n) => {
                            if !*dynamic {
                                out.push('\\');
                                out.push(n);
                            }
                        }
                        None => return Err(ParseError::Unterminated),
                    }
                    self.pos += 2;
                }
                Some('$') => self.dollar(word, out, dynamic)?,
                Some('`') => {
                    self.pos += 1;
                    self.backtick(word)?;
                    *dynamic = true;
                }
                Some(c) => {
                    if !*dynamic {
                        out.push(c);
                    }
                    self.pos += 1;
                }
            }
        }
    }

    /// `{a,b}` / `{a..b}` from the cursor (a `{`): bash expands it even when
    /// an element is quoted (`{"a",b}`), so quoted spans are skipped, not a
    /// stop (#H5). A separator or opener outside a quote ends the scan.
    fn brace_expansion(&self) -> bool {
        let mut depth = 0;
        let mut k = 0;
        let mut seen = false;
        while let Some(c) = self.peek(k) {
            match c {
                '\'' | '"' => {
                    k += 1;
                    while let Some(q) = self.peek(k) {
                        k += 1;
                        if q == c {
                            break;
                        }
                    }
                    continue;
                }
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let body: String = self.chars[self.pos..self.pos + k].iter().collect();
                        return seen || body.contains("..");
                    }
                }
                ',' if depth == 1 => seen = true,
                c if c.is_whitespace() || is_op_char(c) => return false,
                _ => {}
            }
            k += 1;
        }
        false
    }

    fn word(&mut self) -> Result<Word, ParseError> {
        let start = self.pos;
        let mut word = Word::default();
        let mut out = String::new();
        let mut dynamic = false;
        let mut first = true;
        while let Some(c) = self.peek(0) {
            if c == ' ' || c == '\t' || c == '\n' || is_op_char(c) {
                break;
            }
            match c {
                '\'' => {
                    self.pos += 1;
                    word.quoted = true;
                    let s = self.pos;
                    self.skip_until('\'')?;
                    if !dynamic {
                        out.extend(&self.chars[s..self.pos - 1]);
                    }
                }
                '"' => {
                    self.pos += 1;
                    let mut text = String::new();
                    self.dquote_into(&mut word, &mut text, &mut dynamic)?;
                    out.push_str(&text);
                }
                '\\' => {
                    word.quoted = true;
                    if let Some(n) = self.peek(1)
                        && n != '\n'
                        && !dynamic
                    {
                        out.push(n);
                    }
                    self.pos += 2;
                }
                '$' => self.dollar(&mut word, &mut out, &mut dynamic)?,
                '`' => {
                    self.pos += 1;
                    self.backtick(&mut word)?;
                    dynamic = true;
                }
                '*' | '?' | '[' => {
                    dynamic = true;
                    self.pos += 1;
                }
                '{' if self.brace_expansion() => {
                    dynamic = true;
                    self.pos += 1;
                }
                '~' if first => {
                    dynamic = true;
                    self.pos += 1;
                }
                other => {
                    if !dynamic {
                        out.push(other);
                    }
                    self.pos += 1;
                }
            }
            first = false;
        }
        word.raw = self.chars[start..self.pos.min(self.chars.len())]
            .iter()
            .collect();
        word.value = out;
        word.complete = !dynamic;
        Ok(word)
    }

    fn script(&mut self, until_paren: bool) -> Result<Script, ParseError> {
        let mut script = Script::default();
        let mut current = Command::default();
        let mut cmd_pos = true;
        let mut paren = 0usize;
        let mut case_stack: Vec<CaseState> = Vec::new();
        let mut for_state = 0u8; // 1: expect name, 2: data words
        let mut test_mode = false;
        let mut skip_function_name = false;
        let finish = |script: &mut Script, current: &mut Command| {
            let cmd = std::mem::take(current);
            if !cmd.is_empty() {
                script.items.push(Item::Cmd(cmd));
            }
        };
        loop {
            let tok = self.next_tok()?;
            let case = case_stack.last().copied().unwrap_or(CaseState::None);
            match tok {
                Tok::End => {
                    finish(&mut script, &mut current);
                    if until_paren {
                        return Err(ParseError::Unterminated);
                    }
                    for _ in 0..paren {
                        script.items.push(Item::Pop);
                    }
                    return Ok(script);
                }
                Tok::Word(w) => {
                    let bare = w.bare().map(str::to_owned);
                    if case == CaseState::Subject {
                        finish(&mut script, &mut current);
                        script.items.push(Item::Cmd(Command {
                            words: vec![w],
                            keyword: true,
                            ..Command::default()
                        }));
                        *case_stack.last_mut().expect("in case") = CaseState::In;
                        continue;
                    }
                    if case == CaseState::In {
                        *case_stack.last_mut().expect("in case") = CaseState::Patterns;
                        continue;
                    }
                    if case == CaseState::Patterns {
                        if bare.as_deref() == Some("esac") {
                            case_stack.pop();
                            cmd_pos = true;
                        }
                        continue;
                    }
                    if skip_function_name {
                        skip_function_name = false;
                        continue;
                    }
                    if for_state == 1 {
                        for_state = 2;
                        current.keyword = true;
                        continue;
                    }
                    if for_state == 2 {
                        if bare.as_deref() != Some("in") {
                            current.words.push(w);
                        }
                        continue;
                    }
                    if test_mode {
                        if bare.as_deref() == Some("]]") {
                            test_mode = false;
                            finish(&mut script, &mut current);
                            cmd_pos = true;
                        } else {
                            current.words.push(w);
                        }
                        continue;
                    }
                    if cmd_pos && let Some(b) = bare.as_deref() {
                        if RESERVED_SKIP.contains(&b) {
                            continue;
                        }
                        if b == "esac" && case == CaseState::Body {
                            case_stack.pop();
                            continue;
                        }
                        match b {
                            "time" => continue,
                            "case" => {
                                case_stack.push(CaseState::Subject);
                                continue;
                            }
                            "for" | "select" => {
                                for_state = 1;
                                continue;
                            }
                            "function" => {
                                skip_function_name = true;
                                continue;
                            }
                            "[[" => {
                                test_mode = true;
                                current.keyword = true;
                                continue;
                            }
                            _ => {}
                        }
                    }
                    if cmd_pos && current.words.is_empty() && is_assignment(&w) {
                        current.assignments.push(assignment_value(&w, self.depth)?);
                        current
                            .assignment_names
                            .push(w.raw[..w.raw.find('=').unwrap_or(0)].to_owned());
                        continue;
                    }
                    current.words.push(w);
                    cmd_pos = false;
                }
                Tok::Op(op) => match op {
                    ">" | ">>" | ">|" | "&>" | "&>>" | "<>" | "<" | "<<" | "<<-" | "<<<" | ">&"
                    | "<&" => {
                        let target = match self.next_tok()? {
                            Tok::Word(w) => w,
                            _ => return Err(ParseError::Unterminated),
                        };
                        let kind = match op {
                            "<" => RedirectKind::Read,
                            "<<" | "<<-" => {
                                self.heredocs.push((target.value.clone(), op == "<<-"));
                                RedirectKind::HereDoc
                            }
                            "<<<" => RedirectKind::HereString,
                            ">&" | "<&" => {
                                let fd = target.bare().is_some_and(|t| {
                                    t == "-"
                                        || (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
                                });
                                if fd || op == "<&" {
                                    RedirectKind::Dup
                                } else {
                                    RedirectKind::Write
                                }
                            }
                            _ => RedirectKind::Write,
                        };
                        current.redirects.push(Redirect { kind, target });
                    }
                    ";;" | ";&" | ";;&" => {
                        finish(&mut script, &mut current);
                        if let Some(state) = case_stack.last_mut() {
                            *state = CaseState::Patterns;
                        }
                        cmd_pos = true;
                    }
                    ";" | "&" | "&&" | "||" | "|" | "|&" | "\n" => {
                        finish(&mut script, &mut current);
                        for_state = 0;
                        cmd_pos = true;
                    }
                    "(" => {
                        if case == CaseState::Patterns {
                            continue;
                        }
                        if cmd_pos {
                            finish(&mut script, &mut current);
                            script.items.push(Item::Push);
                            paren += 1;
                        }
                    }
                    ")" => {
                        if case == CaseState::Patterns {
                            *case_stack.last_mut().expect("in case") = CaseState::Body;
                            cmd_pos = true;
                            continue;
                        }
                        finish(&mut script, &mut current);
                        cmd_pos = true;
                        if paren > 0 {
                            paren -= 1;
                            script.items.push(Item::Pop);
                        } else if until_paren {
                            return Ok(script);
                        }
                    }
                    _ => {}
                },
                Tok::Newline => {
                    if case == CaseState::Patterns || case == CaseState::In {
                        continue;
                    }
                    finish(&mut script, &mut current);
                    for_state = 0;
                    cmd_pos = true;
                }
            }
        }
    }
}

/// `NAME=…` with a literal, unquoted name.
fn is_assignment(w: &Word) -> bool {
    let Some(eq) = w.raw.find('=') else {
        return false;
    };
    let name = &w.raw[..eq];
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The value word of an assignment (or of `--flag=value`).
fn assignment_value(w: &Word, depth: usize) -> Result<Word, ParseError> {
    let eq = w.raw.find('=').unwrap_or(0);
    lex_word(&w.raw[eq + 1..], depth)
}

/// Lex one word from text (`--flag=value` values, assignment values).
pub fn lex_word(text: &str, depth: usize) -> Result<Word, ParseError> {
    if text.is_empty() {
        return Ok(Word {
            complete: true,
            ..Word::default()
        });
    }
    let chars: Vec<char> = text.chars().collect();
    let mut parser = Parser {
        chars: &chars,
        pos: 0,
        depth,
        heredocs: Vec::new(),
    };
    let mut word = parser.word()?;
    if parser.pos < chars.len() {
        // operator characters inside the raw text: keep the prefix only
        word.complete = false;
    }
    Ok(word)
}

/// The value of `--flag=value` / `-o=value` style words.
pub fn flag_value(w: &Word) -> Option<Word> {
    if !w.raw.starts_with('-') {
        return None;
    }
    let eq = w.raw.find('=')?;
    if w.raw[..eq].contains(['\'', '"', '\\', '$']) {
        return None;
    }
    lex_word(&w.raw[eq + 1..], 0).ok()
}

/// Parse a command string.
pub fn parse(src: &str) -> Result<Script, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut parser = Parser {
        chars: &chars,
        pos: 0,
        depth: 0,
        heredocs: Vec::new(),
    };
    parser.script(false)
}

/// Parse a nested script text (`sh -c '…'`) at `depth`.
pub fn parse_nested(src: &str, depth: usize) -> Result<Script, ParseError> {
    if depth > MAX_DEPTH {
        return Err(ParseError::TooDeep);
    }
    let chars: Vec<char> = src.chars().collect();
    let mut parser = Parser {
        chars: &chars,
        pos: 0,
        depth,
        heredocs: Vec::new(),
    };
    parser.script(false)
}

/// Quote-aware word split of a command for the spool argv (no expansion;
/// operators stay words). `None` for an unterminated quote.
pub fn argv_words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        other => current.push(other),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            let next = chars.next()?;
                            if !matches!(next, '"' | '\\' | '$' | '`') {
                                current.push('\\');
                            }
                            current.push(next);
                        }
                        other => current.push(other),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next()
                    && n != '\n'
                {
                    current.push(n);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            other => {
                in_word = true;
                current.push(other);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmds(src: &str) -> Vec<Command> {
        parse(src).unwrap().commands().cloned().collect()
    }

    fn names(src: &str) -> Vec<String> {
        cmds(src)
            .iter()
            .filter(|c| !c.keyword)
            .filter_map(|c| c.words.first().map(|w| w.raw.clone()))
            .collect()
    }

    #[test]
    fn reserved_words_count_only_as_bare_literals_in_command_position() {
        assert_eq!(names("! af status"), ["af"]);
        assert_eq!(names("'!' af status"), ["'!'"]);
        assert_eq!(names("if af status; then af x; fi"), ["af", "af"]);
        assert_eq!(names("{ af status; }"), ["af"]);
        assert_eq!(names("echo if then"), ["echo"]);
        assert_eq!(names("case x in x) af status;; y|z) b;; esac"), ["af", "b"]);
        assert_eq!(names("time af status"), ["af"]);
        assert_eq!(names("$X af status"), ["$X"]);
    }

    #[test]
    fn redirections_fd_syntax_and_heredocs() {
        let c = &cmds("swift build 2>/dev/null 1>&2")[0];
        assert_eq!(c.redirects.len(), 2);
        assert_eq!(c.redirects[0].target.value, "/dev/null");
        assert_eq!(c.redirects[1].kind, RedirectKind::Dup);
        let c = &cmds("touch '2>/dev/null'")[0];
        assert!(c.redirects.is_empty());
        assert_eq!(c.words[1].value, "2>/dev/null");
        let all = cmds("python3 - <<'PY'\nopen('x','w')\nPY\necho done");
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].words[0].value, "echo");
        let all = cmds("cat <<< tag\ntouch f\n");
        assert_eq!(all[1].words[0].value, "touch");
    }

    #[test]
    fn static_prefixes_and_substitutions() {
        let c = &cmds("cp x ../b/$name")[0];
        assert_eq!(c.words[2].value, "../b/");
        assert!(!c.words[2].complete);
        let c = &cmds("touch $'../b/x'")[0];
        assert_eq!(c.words[1].value, "../b/x");
        assert!(c.words[1].complete);
        let c = &cmds("echo $(touch ../b/x)")[0];
        assert_eq!(c.words[1].subs.len(), 1);
        let c = &cmds("VAR=../b/f cmd")[0];
        assert_eq!(c.assignments[0].value, "../b/f");
        assert_eq!(cmds("cat ${x:-\"}\"} && touch f").len(), 2);
        assert_eq!(cmds("echo ok # x y").len(), 1);
        assert_eq!(cmds("echo ok # x y")[0].words.len(), 2);
    }

    #[test]
    fn ansi_c_quoting_decodes_like_bash() {
        let c = &cmds(r"rm $'\x2ftmp\057x' $'\u0041\t\cA'")[0];
        assert_eq!(c.words[1].value, "/tmp/x");
        assert!(c.words[1].complete);
        assert_eq!(c.words[2].value, "A\t\u{1}");
    }

    #[test]
    fn process_substitutions_and_braces_are_dynamic_words() {
        let c = &cmds("diff <(rm -rf x) >(cat) {a,b}/f a{1..3} {x}")[0];
        assert_eq!(c.words[1].subs.len(), 1);
        assert_eq!(c.words[2].subs.len(), 1);
        assert!(!c.words[3].complete && c.words[3].value.is_empty());
        assert_eq!(c.words[4].value, "a");
        assert!(c.words[5].complete);
    }

    #[test]
    fn deep_or_unterminated_input_is_an_error_not_a_panic() {
        let deep = format!("echo {}x{}", "$(".repeat(5000), ")".repeat(5000));
        assert_eq!(parse(&deep), Err(ParseError::TooDeep));
        assert_eq!(parse("echo \"open("), Err(ParseError::Unterminated));
        for src in ["((", "))", ";;", "case", "<", "a >", "$(", "`", "${", "\\"] {
            let _ = parse(src);
        }
    }
}
