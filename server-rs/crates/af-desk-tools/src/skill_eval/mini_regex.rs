#[derive(Debug, Clone)]
enum Atom {
    Any,
    Literal(char),
    Class {
        negated: bool,
        ranges: Vec<ClassItem>,
    },
    AnchorStart,
    AnchorEnd,
    WordBoundary,
}

#[derive(Debug, Clone)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

#[derive(Debug, Clone)]
enum Inst {
    Match,
    Atom(Atom),
    Jump(usize),
    Split(usize, usize),
}

pub struct MiniRegex {
    program: Vec<Inst>,
    case_insensitive: bool,
    strict_end: bool,
}

fn is_word_char(ch: char, strict: bool) -> bool {
    if strict {
        ch.is_ascii_alphanumeric() || ch == '_'
    } else {
        ch.is_alphanumeric() || ch == '_'
    }
}

fn is_space_char(ch: char, strict: bool) -> bool {
    if strict {
        ch != '\u{0085}' && (ch == '\u{FEFF}' || ch.is_whitespace())
    } else {
        ch.is_whitespace()
    }
}

impl ClassItem {
    fn matches(&self, ch: char, ci: bool, strict: bool) -> bool {
        match self {
            Self::Single(c) => chars_eq(ch, *c, ci),
            Self::Range(lo, hi) => {
                if ci {
                    let lc = ch.to_ascii_lowercase();
                    let llo = lo.to_ascii_lowercase();
                    let lhi = hi.to_ascii_lowercase();
                    lc >= llo && lc <= lhi
                } else {
                    ch >= *lo && ch <= *hi
                }
            }
            Self::Digit => ch.is_ascii_digit(),
            Self::NonDigit => !ch.is_ascii_digit(),
            Self::Word => is_word_char(ch, strict),
            Self::NonWord => !is_word_char(ch, strict),
            Self::Space => is_space_char(ch, strict),
            Self::NonSpace => !is_space_char(ch, strict),
        }
    }
}

fn chars_eq(a: char, b: char, ci: bool) -> bool {
    if ci {
        a.to_lowercase().eq(b.to_lowercase())
    } else {
        a == b
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Empty,
    Atom(Atom),
    Concat(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        inner: Box<Expr>,
        min: usize,
        max: Option<usize>,
    },
}

const MAX_REGEX_DEPTH: usize = 64;
const MAX_QUANTIFIER_BOUND: usize = 256;
const MAX_PROGRAM_INSTS: usize = 8_192;
const MAX_COMPILE_STEPS: usize = 16_384;

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
    strict: bool,
    _raw: &'a str,
}

impl<'a> Parser<'a> {
    fn new(pattern: &'a str, strict: bool) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
            depth: 0,
            strict,
            _raw: pattern,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<Expr, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(Expr::Empty))
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Expr, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_quantified()?);
        }
        if items.is_empty() {
            Ok(Expr::Empty)
        } else if items.len() == 1 {
            Ok(items.pop().unwrap_or(Expr::Empty))
        } else {
            Ok(Expr::Concat(items))
        }
    }

    fn parse_quantified(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        let mut quantified = false;
        loop {
            let bounds = match self.peek() {
                Some('*') => {
                    self.next();
                    Some((0, None))
                }
                Some('+') => {
                    self.next();
                    Some((1, None))
                }
                Some('?') => {
                    self.next();
                    Some((0, Some(1)))
                }
                Some('{') => self.try_parse_brace_quantifier()?,
                _ => None,
            };
            let Some((min, max)) = bounds else {
                break;
            };
            if self.peek() == Some('?') {
                self.next();
            }
            if self.strict
                && (quantified
                    || matches!(
                        expr,
                        Expr::Atom(Atom::AnchorStart | Atom::AnchorEnd | Atom::WordBoundary)
                    ))
            {
                return Err(if quantified {
                    "Duplicate quantifier in regex"
                } else {
                    "Nothing to repeat in regex"
                }
                .to_string());
            }
            quantified = true;
            expr = Expr::Repeat {
                inner: Box::new(expr),
                min,
                max,
            };
        }
        Ok(expr)
    }

    fn try_parse_brace_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let saved = self.pos;
        if self.next() != Some('{') {
            self.pos = saved;
            return Ok(None);
        }
        let min_str = self.read_digits();
        if min_str.is_empty() {
            self.pos = saved;
            return Ok(None);
        }
        let Ok(min) = min_str.parse::<usize>() else {
            return Err(format!("Regex quantifier bound out of range: '{min_str}'"));
        };
        match self.peek() {
            Some('}') => {
                self.next();
                if min > MAX_QUANTIFIER_BOUND {
                    return Err(format!(
                        "Regex quantifier {{{min}}} exceeds maximum bound {MAX_QUANTIFIER_BOUND}"
                    ));
                }
                Ok(Some((min, Some(min))))
            }
            Some(',') => {
                self.next();
                let max_str = self.read_digits();
                if self.next() != Some('}') {
                    self.pos = saved;
                    return Ok(None);
                }
                if min > MAX_QUANTIFIER_BOUND {
                    return Err(format!(
                        "Regex quantifier {{{min},...}} exceeds maximum bound {MAX_QUANTIFIER_BOUND}"
                    ));
                }
                if max_str.is_empty() {
                    Ok(Some((min, None)))
                } else {
                    let Ok(max) = max_str.parse::<usize>() else {
                        return Err(format!("Regex quantifier bound out of range: '{max_str}'"));
                    };
                    if max < min {
                        return Err(format!(
                            "Invalid regex quantifier {{{min},{max}}}: max < min"
                        ));
                    }
                    if max > MAX_QUANTIFIER_BOUND {
                        return Err(format!(
                            "Regex quantifier {{{min},{max}}} exceeds maximum bound {MAX_QUANTIFIER_BOUND}"
                        ));
                    }
                    Ok(Some((min, Some(max))))
                }
            }
            _ => {
                self.pos = saved;
                Ok(None)
            }
        }
    }

    fn read_digits(&mut self) -> String {
        let mut s = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() {
                s.push(ch);
                self.next();
            } else {
                break;
            }
        }
        s
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let ch = self
            .next()
            .ok_or_else(|| "Unexpected end of regex pattern".to_string())?;
        match ch {
            '.' => Ok(Expr::Atom(Atom::Any)),
            '^' => Ok(Expr::Atom(Atom::AnchorStart)),
            '$' => Ok(Expr::Atom(Atom::AnchorEnd)),
            '(' => {
                if self.depth >= MAX_REGEX_DEPTH {
                    return Err(format!(
                        "Regex nesting depth exceeds maximum {MAX_REGEX_DEPTH}"
                    ));
                }
                self.depth += 1;
                if self.peek() == Some('?') && self.chars.get(self.pos + 1) == Some(&':') {
                    self.pos += 2;
                }
                let inner = self.parse_alt()?;
                self.depth = self.depth.saturating_sub(1);
                if self.next() != Some(')') {
                    return Err("Unclosed group '(' in regex".to_string());
                }
                Ok(inner)
            }
            '[' => self.parse_char_class(),
            '\\' => self.parse_escape(),
            '{' if self.strict => {
                self.pos -= 1;
                if self.try_parse_brace_quantifier()?.is_some() {
                    return Err("Nothing to repeat in regex".to_string());
                }
                self.next();
                Ok(Expr::Atom(Atom::Literal('{')))
            }
            '*' | '+' | '?' if self.strict => Err("Nothing to repeat in regex".to_string()),
            other => Ok(Expr::Atom(Atom::Literal(other))),
        }
    }

    fn parse_escape(&mut self) -> Result<Expr, String> {
        let esc = self
            .next()
            .ok_or_else(|| "Trailing backslash in regex".to_string())?;
        let atom = match esc {
            'd' => Atom::Class {
                negated: false,
                ranges: vec![ClassItem::Digit],
            },
            'D' => Atom::Class {
                negated: false,
                ranges: vec![ClassItem::NonDigit],
            },
            'w' => Atom::Class {
                negated: false,
                ranges: vec![ClassItem::Word],
            },
            'W' => Atom::Class {
                negated: false,
                ranges: vec![ClassItem::NonWord],
            },
            's' => Atom::Class {
                negated: false,
                ranges: vec![ClassItem::Space],
            },
            'S' => Atom::Class {
                negated: false,
                ranges: vec![ClassItem::NonSpace],
            },
            'b' => Atom::WordBoundary,
            'n' => Atom::Literal('\n'),
            'r' => Atom::Literal('\r'),
            't' => Atom::Literal('\t'),
            other if self.strict && other.is_ascii_alphanumeric() => {
                return Err(format!("Unsupported regex escape '\\{other}'"));
            }
            other => Atom::Literal(other),
        };
        Ok(Expr::Atom(atom))
    }

    fn parse_class_item_char(&mut self) -> Result<ClassItem, String> {
        let ch = self
            .next()
            .ok_or_else(|| "Unclosed character class '[' in regex".to_string())?;
        if ch == '\\' {
            let esc = self
                .next()
                .ok_or_else(|| "Trailing backslash in character class".to_string())?;
            return Ok(match esc {
                'd' => ClassItem::Digit,
                'D' => ClassItem::NonDigit,
                'w' => ClassItem::Word,
                'W' => ClassItem::NonWord,
                's' => ClassItem::Space,
                'S' => ClassItem::NonSpace,
                'n' => ClassItem::Single('\n'),
                'r' => ClassItem::Single('\r'),
                't' => ClassItem::Single('\t'),
                other if self.strict && other.is_ascii_alphanumeric() => {
                    return Err(format!("Unsupported regex escape '\\{other}'"));
                }
                other => ClassItem::Single(other),
            });
        }
        Ok(ClassItem::Single(ch))
    }

    fn parse_char_class(&mut self) -> Result<Expr, String> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ']' && (self.strict || !ranges.is_empty()) {
                self.next();
                return Ok(Expr::Atom(Atom::Class { negated, ranges }));
            }
            let first = self.parse_class_item_char()?;
            if let ClassItem::Single(lo) = first
                && self.peek() == Some('-')
                && self.chars.get(self.pos + 1) != Some(&']')
            {
                self.next();
                let second = self.parse_class_item_char()?;
                if let ClassItem::Single(hi) = second {
                    if self.strict && lo > hi {
                        return Err("Invalid character range in regex".to_string());
                    }
                    ranges.push(ClassItem::Range(lo, hi));
                    continue;
                }
                ranges.push(ClassItem::Single(lo));
                ranges.push(ClassItem::Single('-'));
                ranges.push(second);
                continue;
            }
            ranges.push(first);
        }
        Err("Unclosed character class '[' in regex".to_string())
    }
}

fn push_inst(prog: &mut Vec<Inst>, inst: Inst) -> Result<(), String> {
    if prog.len() >= MAX_PROGRAM_INSTS {
        return Err(format!(
            "Regex program exceeds maximum {MAX_PROGRAM_INSTS} instructions"
        ));
    }
    prog.push(inst);
    Ok(())
}

fn compile_expr(expr: &Expr, prog: &mut Vec<Inst>, steps: &mut usize) -> Result<(), String> {
    *steps += 1;
    if *steps > MAX_COMPILE_STEPS {
        return Err(format!(
            "Regex compile exceeds maximum {MAX_COMPILE_STEPS} steps"
        ));
    }
    match expr {
        Expr::Empty => {}
        Expr::Atom(atom) => push_inst(prog, Inst::Atom(atom.clone()))?,
        Expr::Concat(items) => {
            for item in items {
                compile_expr(item, prog, steps)?;
            }
        }
        Expr::Alt(branches) => {
            if branches.is_empty() {
                return Ok(());
            }
            let mut jump_patches = Vec::new();
            for (idx, branch) in branches.iter().enumerate() {
                if idx + 1 == branches.len() {
                    compile_expr(branch, prog, steps)?;
                } else {
                    let split_pos = prog.len();
                    push_inst(prog, Inst::Split(0, 0))?;
                    let left_start = prog.len();
                    compile_expr(branch, prog, steps)?;
                    let jump_pos = prog.len();
                    push_inst(prog, Inst::Jump(0))?;
                    jump_patches.push(jump_pos);
                    let right_start = prog.len();
                    if let Some(slot) = prog.get_mut(split_pos) {
                        *slot = Inst::Split(left_start, right_start);
                    }
                }
            }
            let end_pos = prog.len();
            for jp in jump_patches {
                if let Some(slot) = prog.get_mut(jp) {
                    *slot = Inst::Jump(end_pos);
                }
            }
        }
        Expr::Repeat { inner, min, max } => {
            let capped_min = (*min).min(256);
            if capped_min > 0 {
                let before = prog.len();
                compile_expr(inner, prog, steps)?;
                if prog.len() == before {
                    return Ok(());
                }
                for _ in 1..capped_min {
                    compile_expr(inner, prog, steps)?;
                }
            }
            match max {
                Some(hi) => {
                    let extra = hi.saturating_sub(capped_min).min(256);
                    for i in 0..extra {
                        let split_pos = prog.len();
                        push_inst(prog, Inst::Split(0, 0))?;
                        let body_start = prog.len();
                        compile_expr(inner, prog, steps)?;
                        let after = prog.len();
                        if i == 0 && after == body_start {
                            prog.truncate(split_pos);
                            return Ok(());
                        }
                        if let Some(slot) = prog.get_mut(split_pos) {
                            *slot = Inst::Split(body_start, after);
                        }
                    }
                }
                None => {
                    let split_pos = prog.len();
                    push_inst(prog, Inst::Split(0, 0))?;
                    let body_start = prog.len();
                    compile_expr(inner, prog, steps)?;
                    if prog.len() == body_start {
                        prog.truncate(split_pos);
                        return Ok(());
                    }
                    push_inst(prog, Inst::Jump(split_pos))?;
                    let after = prog.len();
                    if let Some(slot) = prog.get_mut(split_pos) {
                        *slot = Inst::Split(body_start, after);
                    }
                }
            }
        }
    }
    Ok(())
}

impl MiniRegex {
    pub fn new(pattern: &str, case_insensitive: bool) -> Result<Self, String> {
        Self::compile(pattern, case_insensitive, false)
    }

    pub fn new_strict(pattern: &str) -> Result<Self, String> {
        Self::compile(pattern, false, true)
    }

    fn compile(pattern: &str, case_insensitive: bool, strict_end: bool) -> Result<Self, String> {
        let mut parser = Parser::new(pattern, strict_end);
        let expr = parser.parse_alt()?;
        if parser.pos < parser.chars.len() {
            return Err(format!(
                "Unexpected trailing characters in regex at {}",
                parser.pos
            ));
        }
        let mut program = Vec::new();
        let mut steps = 0usize;
        compile_expr(&expr, &mut program, &mut steps)?;
        push_inst(&mut program, Inst::Match)?;
        Ok(Self {
            program,
            case_insensitive,
            strict_end,
        })
    }

    pub fn is_match(&self, haystack: &str) -> bool {
        let chars: Vec<char> = haystack.chars().collect();
        let mut current = Vec::new();
        let mut next = Vec::new();
        let mut visited = vec![0usize; self.program.len()];
        let mut epoch = 0usize;
        for pos in 0..=chars.len() {
            epoch += 1;
            for &pc in &current {
                visited[pc] = epoch;
            }
            self.add_state(&mut current, &mut visited, epoch, 0, &chars, pos);
            if current
                .iter()
                .any(|&pc| matches!(self.program.get(pc), Some(Inst::Match)))
            {
                return true;
            }
            let Some(&ch) = chars.get(pos) else {
                break;
            };
            next.clear();
            epoch += 1;
            for &pc in &current {
                if let Some(Inst::Atom(atom)) = self.program.get(pc)
                    && self.atom_consumes(atom, ch)
                {
                    self.add_state(&mut next, &mut visited, epoch, pc + 1, &chars, pos + 1);
                }
            }
            std::mem::swap(&mut current, &mut next);
        }
        false
    }

    fn atom_consumes(&self, atom: &Atom, ch: char) -> bool {
        match atom {
            Atom::Any => {
                ch != '\n' && (!self.strict_end || !matches!(ch, '\r' | '\u{2028}' | '\u{2029}'))
            }
            Atom::Literal(expected) => chars_eq(ch, *expected, self.case_insensitive),
            Atom::Class { negated, ranges } => {
                let matched = ranges
                    .iter()
                    .any(|item| item.matches(ch, self.case_insensitive, self.strict_end));
                if *negated { !matched } else { matched }
            }
            Atom::AnchorStart | Atom::AnchorEnd | Atom::WordBoundary => false,
        }
    }

    fn add_state(
        &self,
        list: &mut Vec<usize>,
        visited: &mut [usize],
        epoch: usize,
        pc: usize,
        chars: &[char],
        pos: usize,
    ) {
        let mut stack = vec![pc];
        while let Some(cur) = stack.pop() {
            if cur >= self.program.len() || visited.get(cur).copied().unwrap_or(epoch) == epoch {
                continue;
            }
            if let Some(slot) = visited.get_mut(cur) {
                *slot = epoch;
            }
            match self.program.get(cur) {
                Some(Inst::Jump(target)) => stack.push(*target),
                Some(Inst::Split(a, b)) => {
                    stack.push(*b);
                    stack.push(*a);
                }
                Some(Inst::Atom(Atom::AnchorStart)) => {
                    if pos == 0 {
                        stack.push(cur + 1);
                    }
                }
                Some(Inst::Atom(Atom::AnchorEnd)) => {
                    let at_end = pos == chars.len()
                        || (!self.strict_end
                            && pos + 1 == chars.len()
                            && chars.get(pos) == Some(&'\n'));
                    if at_end {
                        stack.push(cur + 1);
                    }
                }
                Some(Inst::Atom(Atom::WordBoundary)) => {
                    let prev_word = pos
                        .checked_sub(1)
                        .and_then(|i| chars.get(i))
                        .is_some_and(|c| is_word_char(*c, self.strict_end));
                    let next_word = chars
                        .get(pos)
                        .is_some_and(|c| is_word_char(*c, self.strict_end));
                    if prev_word != next_word {
                        stack.push(cur + 1);
                    }
                }
                Some(Inst::Atom(_)) | Some(Inst::Match) => list.push(cur),
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_common_regex_constructs_case_insensitively() {
        let re = MiniRegex::new(r"\bstep\s+[0-9]{1,2}:\s+(?:pass|fail|blocked)\b", true)
            .expect("compile");
        assert!(re.is_match("Run Step  12: PASS now"));
        assert!(!re.is_match("Step 123: UNKNOWN"));

        let anchored = MiniRegex::new(r"^##\s+Workflow$", false).expect("compile");
        assert!(anchored.is_match("## Workflow"));
        assert!(!anchored.is_match("## Workflow extra"));

        let strict = MiniRegex::new_strict(r"^a.b$").expect("strict");
        assert!(strict.is_match("axb") && !strict.is_match("axb\n"));
        assert!(!strict.is_match("a\rb") && !strict.is_match("a\u{2028}b"));
        let bads = "*bad a** [z-a] ((a{100}){100}) {2} ({2}) a|{2} ^* $+ \\b* \\b? ^[^\\u0000-\\u001f]+$ [\\b] \\x41 \\p{L} \\1 \\B";
        for bad in bads.split(' ') {
            assert!(MiniRegex::new_strict(bad).is_err(), "reject {bad}");
        }
        assert!(MiniRegex::new("((a{100}){100})", false).is_err());
        let empty_rep = MiniRegex::new_strict("((((((){256}){256}){256}){256}){256})").unwrap();
        assert!(empty_rep.is_match(""));
        let zero_rep = MiniRegex::new_strict("(((((a{0}){256}){256}){256}){256}){256}").unwrap();
        assert!(zero_rep.is_match("x"));
        assert!(!MiniRegex::new_strict("[]").unwrap().is_match("a"));
        assert!(MiniRegex::new_strict("[^]").unwrap().is_match("\n"));
        let empty_tail = MiniRegex::new_strict("[]a]").unwrap();
        assert!(!empty_tail.is_match("]") && !empty_tail.is_match("a]"));
        let linear = MiniRegex::new_strict("a+b").unwrap();
        assert!(!linear.is_match(&"a".repeat(120_000)));
        assert!(linear.is_match(&format!("{}b", "a".repeat(120_000))));
    }
}
