use super::jstext::{is_js_space, is_js_word};

const UNBOUNDED: u32 = u32::MAX;
const NO_SLOT: usize = usize::MAX;

#[derive(Clone, Copy)]
enum ClassItem {
    Range(char, char),
    Digit,
    NotDigit,
    Word,
    NotWord,
    Space,
    NotSpace,
}

impl ClassItem {
    fn matches(self, c: char) -> bool {
        match self {
            ClassItem::Range(lo, hi) => (lo..=hi).contains(&c),
            ClassItem::Digit => c.is_ascii_digit(),
            ClassItem::NotDigit => !c.is_ascii_digit(),
            ClassItem::Word => is_js_word(c),
            ClassItem::NotWord => !is_js_word(c),
            ClassItem::Space => is_js_space(c),
            ClassItem::NotSpace => !is_js_space(c),
        }
    }
}

struct ClassSet {
    negated: bool,
    items: Vec<ClassItem>,
}

impl ClassSet {
    fn matches(&self, c: char, icase: bool) -> bool {
        let mut hit = self.items.iter().any(|item| item.matches(c));
        if !hit && icase && c.is_ascii_alphabetic() {
            let swapped = if c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            };
            hit = self.items.iter().any(|item| item.matches(swapped));
        }
        hit != self.negated
    }
}

#[derive(Clone, Copy)]
enum Single {
    Char(char),
    CharFold(char),
    Any,
    Class(usize),
}

enum Node {
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Atom(Single),
    Group(Box<Node>, usize),
    Repeat {
        node: Box<Node>,
        min: u32,
        max: Option<u32>,
    },
    Start,
    End,
    WordBoundary,
    NotWordBoundary,
    NegLook(Box<Node>),
    Backref(usize),
}

fn nullable(node: &Node) -> bool {
    match node {
        Node::Cat(items) => items.iter().all(nullable),
        Node::Alt(items) => items.iter().any(nullable),
        Node::Atom(_) => false,
        Node::Group(inner, _) => nullable(inner),
        Node::Repeat { node, min, .. } => *min == 0 || nullable(node),
        Node::Start
        | Node::End
        | Node::WordBoundary
        | Node::NotWordBoundary
        | Node::NegLook(_)
        | Node::Backref(_) => true,
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    groups: usize,
    classes: Vec<ClassSet>,
    icase: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut alts = vec![self.parse_cat()?];
        while self.eat('|') {
            alts.push(self.parse_cat()?);
        }
        Ok(if alts.len() == 1 {
            alts.remove(0)
        } else {
            Node::Alt(alts)
        })
    }

    fn parse_cat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            items.push(self.parse_term()?);
        }
        Ok(Node::Cat(items))
    }

    fn parse_term(&mut self) -> Result<Node, String> {
        let atom = self.parse_atom()?;
        let Some((min, max)) = self.parse_quantifier()? else {
            return Ok(atom);
        };
        if self.peek() == Some('?') {
            return Err("lazy quantifier unsupported".to_string());
        }
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
        })
    }

    fn parse_quantifier(&mut self) -> Result<Option<(u32, Option<u32>)>, String> {
        match self.peek() {
            Some('*') => {
                self.pos += 1;
                Ok(Some((0, None)))
            }
            Some('+') => {
                self.pos += 1;
                Ok(Some((1, None)))
            }
            Some('?') => {
                self.pos += 1;
                Ok(Some((0, Some(1))))
            }
            Some('{') => Ok(self.parse_braces()),
            _ => Ok(None),
        }
    }

    fn parse_braces(&mut self) -> Option<(u32, Option<u32>)> {
        let mut i = self.pos + 1;
        let read_number = |i: &mut usize, chars: &[char]| -> Option<u32> {
            let start = *i;
            let mut value: u32 = 0;
            while let Some(d) = chars.get(*i).and_then(|c| c.to_digit(10)) {
                value = value.checked_mul(10)?.checked_add(d)?;
                *i += 1;
            }
            (*i > start).then_some(value)
        };
        let min = read_number(&mut i, &self.chars)?;
        let max = if self.chars.get(i) == Some(&',') {
            i += 1;
            if self.chars.get(i) == Some(&'}') {
                None
            } else {
                Some(read_number(&mut i, &self.chars)?)
            }
        } else {
            Some(min)
        };
        if self.chars.get(i) != Some(&'}') {
            return None;
        }
        self.pos = i + 1;
        Some((min, max))
    }

    fn literal(&self, c: char) -> Single {
        if self.icase && c.is_ascii_alphabetic() {
            Single::CharFold(c.to_ascii_lowercase())
        } else {
            Single::Char(c)
        }
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let c = self.peek().ok_or("unexpected end")?;
        self.pos += 1;
        match c {
            '(' => self.parse_group(),
            '[' => self.parse_class(),
            '.' => Ok(Node::Atom(Single::Any)),
            '^' => Ok(Node::Start),
            '$' => Ok(Node::End),
            '\\' => self.parse_escape(),
            '*' | '+' | '?' => Err("nothing to repeat".to_string()),
            other => Ok(Node::Atom(self.literal(other))),
        }
    }

    fn parse_group(&mut self) -> Result<Node, String> {
        let node = if self.eat('?') {
            if self.eat(':') {
                self.parse_alt()?
            } else if self.eat('!') {
                let groups_before = self.groups;
                let inner = self.parse_alt()?;
                if self.groups != groups_before {
                    return Err("capture group inside negative lookahead".to_string());
                }
                Node::NegLook(Box::new(inner))
            } else {
                return Err("unsupported group".to_string());
            }
        } else {
            self.groups += 1;
            let index = self.groups;
            let inner = self.parse_alt()?;
            Node::Group(Box::new(inner), index)
        };
        if !self.eat(')') {
            return Err("unterminated group".to_string());
        }
        Ok(node)
    }

    fn class_atom(&mut self, item: ClassItem) -> Node {
        self.classes.push(ClassSet {
            negated: false,
            items: vec![item],
        });
        Node::Atom(Single::Class(self.classes.len() - 1))
    }

    fn parse_escape(&mut self) -> Result<Node, String> {
        let c = self.peek().ok_or("dangling escape")?;
        self.pos += 1;
        Ok(match c {
            'd' => self.class_atom(ClassItem::Digit),
            'D' => self.class_atom(ClassItem::NotDigit),
            'w' => self.class_atom(ClassItem::Word),
            'W' => self.class_atom(ClassItem::NotWord),
            's' => self.class_atom(ClassItem::Space),
            'S' => self.class_atom(ClassItem::NotSpace),
            'b' => Node::WordBoundary,
            'B' => Node::NotWordBoundary,
            '1'..='9' => Node::Backref(c.to_digit(10).unwrap_or(1) as usize),
            other => Node::Atom(self.literal(simple_escape(other))),
        })
    }

    fn parse_class(&mut self) -> Result<Node, String> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            let c = self.peek().ok_or("unterminated class")?;
            self.pos += 1;
            if c == ']' {
                break;
            }
            let lo = match self.class_char(c)? {
                Ok(ch) => ch,
                Err(item) => {
                    items.push(item);
                    continue;
                }
            };
            if self.peek() == Some('-') && self.peek_at(1).is_some_and(|n| n != ']') {
                self.pos += 1;
                let hc = self.peek().ok_or("unterminated class")?;
                self.pos += 1;
                match self.class_char(hc)? {
                    Ok(hi) => items.push(ClassItem::Range(lo, hi)),
                    Err(item) => {
                        items.push(ClassItem::Range(lo, lo));
                        items.push(ClassItem::Range('-', '-'));
                        items.push(item);
                    }
                }
            } else {
                items.push(ClassItem::Range(lo, lo));
            }
        }
        self.classes.push(ClassSet { negated, items });
        Ok(Node::Atom(Single::Class(self.classes.len() - 1)))
    }

    fn class_char(&mut self, c: char) -> Result<Result<char, ClassItem>, String> {
        if c != '\\' {
            return Ok(Ok(c));
        }
        let e = self.peek().ok_or("dangling escape")?;
        self.pos += 1;
        Ok(match e {
            'd' => Err(ClassItem::Digit),
            'D' => Err(ClassItem::NotDigit),
            'w' => Err(ClassItem::Word),
            'W' => Err(ClassItem::NotWord),
            's' => Err(ClassItem::Space),
            'S' => Err(ClassItem::NotSpace),
            'b' => Ok('\u{8}'),
            other => Ok(simple_escape(other)),
        })
    }
}

fn simple_escape(c: char) -> char {
    match c {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'f' => '\u{c}',
        'v' => '\u{b}',
        other => other,
    }
}

enum Inst {
    Single(Single),
    Rep { atom: Single, min: u32, max: u32 },
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Start,
    End,
    WordBoundary,
    NotWordBoundary,
    NegLook(usize),
    LookMatch,
    Backref(usize),
    Match,
}

enum Frame {
    Branch(usize, usize),
    Cap(usize, usize),
    Rep {
        pc: usize,
        min_pos: usize,
        pos: usize,
    },
}

pub struct LineMask {
    exact: u128,
    folded: u128,
    non_ascii: bool,
}

impl LineMask {
    pub fn new(text: &str) -> LineMask {
        let mut exact = 0u128;
        let mut folded = 0u128;
        let mut non_ascii = false;
        for &b in text.as_bytes() {
            if b < 128 {
                exact |= 1u128 << b;
                folded |= 1u128 << b.to_ascii_lowercase();
            } else {
                non_ascii = true;
            }
        }
        LineMask {
            exact,
            folded,
            non_ascii,
        }
    }
}

struct FirstSet {
    ascii: [bool; 128],
    bits: u128,
    non_ascii: bool,
}

thread_local! {
    static BUDGET: std::cell::Cell<u64> = const { std::cell::Cell::new(u64::MAX) };
    static EXCEEDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ITEMS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub struct BudgetGuard {
    prev_budget: u64,
    prev_exceeded: bool,
    prev_items: u64,
}

impl BudgetGuard {
    pub fn new(steps: u64) -> BudgetGuard {
        let guard = BudgetGuard {
            prev_budget: BUDGET.get(),
            prev_exceeded: EXCEEDED.get(),
            prev_items: ITEMS.get(),
        };
        BUDGET.set(steps);
        EXCEEDED.set(false);
        ITEMS.set(0);
        guard
    }

    pub fn exceeded(&self) -> bool {
        EXCEEDED.get()
    }
}

impl Drop for BudgetGuard {
    fn drop(&mut self) {
        BUDGET.set(self.prev_budget);
        EXCEEDED.set(self.prev_exceeded);
        ITEMS.set(self.prev_items);
    }
}

pub fn budget_left() -> u64 {
    BUDGET.get()
}

pub fn budget_exhausted() -> bool {
    EXCEEDED.get()
}

pub fn trip() {
    EXCEEDED.set(true);
    BUDGET.set(0);
}

pub fn count_item(limit: u64) -> bool {
    let items = ITEMS.get().saturating_add(1);
    ITEMS.set(items);
    if items > limit {
        trip();
        return false;
    }
    true
}

impl FirstSet {
    fn may_appear(&self, mask: &LineMask) -> bool {
        self.bits & mask.exact != 0 || (self.non_ascii && mask.non_ascii)
    }

    fn allows_at(&self, text: &str, pos: usize) -> bool {
        match text.as_bytes().get(pos) {
            Some(&b) if b < 128 => self.ascii[b as usize],
            Some(_) => self.non_ascii,
            None => false,
        }
    }

    fn next_start(&self, text: &str, mut start: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        while start < bytes.len() {
            let b = bytes[start];
            if b < 128 {
                if self.ascii[b as usize] {
                    return Some(start);
                }
            } else if self.non_ascii && text.is_char_boundary(start) {
                return Some(start);
            }
            start += 1;
        }
        None
    }
}

struct Scratch {
    slots: Vec<usize>,
    stack: Vec<Frame>,
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Scratch> = const {
        std::cell::RefCell::new(Scratch { slots: Vec::new(), stack: Vec::new() })
    };
}

struct Required {
    literal: String,
    fold: bool,
    mask: u128,
}

impl Required {
    fn possible(&self, line: &LineMask) -> bool {
        let have = if self.fold { line.folded } else { line.exact };
        self.mask & !have == 0
    }

    fn found_in(&self, text: &str) -> bool {
        let needle = self.literal.as_bytes();
        let hay = text.as_bytes();
        if needle.len() > hay.len() {
            return false;
        }
        let first = needle[0];
        let fold = self.fold;
        let eq = |a: u8, b: u8| {
            if fold {
                a.to_ascii_lowercase() == b
            } else {
                a == b
            }
        };
        (0..=hay.len() - needle.len()).any(|i| {
            eq(hay[i], first)
                && hay[i + 1..i + needle.len()]
                    .iter()
                    .zip(&needle[1..])
                    .all(|(a, b)| eq(*a, *b))
        })
    }
}

struct Guard {
    bits: u128,
    non_ascii: bool,
}

impl Guard {
    #[inline(always)]
    fn allows(&self, c: Option<char>) -> bool {
        match c {
            None => false,
            Some(c) if c.is_ascii() => (self.bits >> (c as u32)) & 1 == 1,
            Some(_) => self.non_ascii,
        }
    }
}

pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<ClassSet>,
    class_ascii: Vec<u128>,
    slots: usize,
    icase: bool,
    anchored: bool,
    first_set: Option<FirstSet>,
    required: Option<Required>,
    split_guard: Vec<u16>,
    guards: Vec<Guard>,
}

pub struct Captures {
    slots: Vec<usize>,
}

impl Captures {
    pub fn span(&self, index: usize) -> Option<(usize, usize)> {
        let start = *self.slots.get(index * 2)?;
        let end = *self.slots.get(index * 2 + 1)?;
        (start != NO_SLOT && end != NO_SLOT).then_some((start, end))
    }

    pub fn get<'t>(&self, text: &'t str, index: usize) -> Option<&'t str> {
        self.span(index).map(|(s, e)| &text[s..e])
    }

    pub fn start(&self) -> usize {
        self.slots[0]
    }

    pub fn end(&self) -> usize {
        self.slots[1]
    }
}

struct Compiler {
    prog: Vec<Inst>,
}

impl Compiler {
    fn emit(&mut self, node: &Node) -> Result<(), String> {
        match node {
            Node::Cat(items) => {
                for item in items {
                    self.emit(item)?;
                }
            }
            Node::Alt(alts) => self.emit_alt(alts)?,
            Node::Atom(single) => self.prog.push(Inst::Single(*single)),
            Node::Group(inner, index) => {
                self.prog.push(Inst::Save(index * 2));
                self.emit(inner)?;
                self.prog.push(Inst::Save(index * 2 + 1));
            }
            Node::Repeat { node, min, max } => self.emit_repeat(node, *min, *max)?,
            Node::Start => self.prog.push(Inst::Start),
            Node::End => self.prog.push(Inst::End),
            Node::WordBoundary => self.prog.push(Inst::WordBoundary),
            Node::NotWordBoundary => self.prog.push(Inst::NotWordBoundary),
            Node::NegLook(inner) => {
                let at = self.prog.len();
                self.prog.push(Inst::NegLook(0));
                self.emit(inner)?;
                self.prog.push(Inst::LookMatch);
                self.prog[at] = Inst::NegLook(self.prog.len());
            }
            Node::Backref(n) => self.prog.push(Inst::Backref(*n)),
        }
        Ok(())
    }

    fn emit_alt(&mut self, alts: &[Node]) -> Result<(), String> {
        let mut jumps = Vec::new();
        for (i, alt) in alts.iter().enumerate() {
            if i + 1 < alts.len() {
                let split = self.prog.len();
                self.prog.push(Inst::Split(0, 0));
                self.emit(alt)?;
                jumps.push(self.prog.len());
                self.prog.push(Inst::Jmp(0));
                let next = self.prog.len();
                self.prog[split] = Inst::Split(split + 1, next);
            } else {
                self.emit(alt)?;
            }
        }
        let end = self.prog.len();
        for j in jumps {
            self.prog[j] = Inst::Jmp(end);
        }
        Ok(())
    }

    fn emit_repeat(&mut self, node: &Node, min: u32, max: Option<u32>) -> Result<(), String> {
        if let Node::Atom(single) = node {
            self.prog.push(Inst::Rep {
                atom: *single,
                min,
                max: max.unwrap_or(UNBOUNDED),
            });
            return Ok(());
        }
        if nullable(node) {
            return Err("nullable repeat body unsupported".to_string());
        }
        for _ in 0..min {
            self.emit(node)?;
        }
        match max {
            None => {
                let at = self.prog.len();
                self.prog.push(Inst::Split(0, 0));
                self.emit(node)?;
                self.prog.push(Inst::Jmp(at));
                self.prog[at] = Inst::Split(at + 1, self.prog.len());
            }
            Some(m) => {
                let mut splits = Vec::new();
                for _ in min..m {
                    splits.push(self.prog.len());
                    self.prog.push(Inst::Split(0, 0));
                    self.emit(node)?;
                }
                let end = self.prog.len();
                for s in splits {
                    self.prog[s] = Inst::Split(s + 1, end);
                }
            }
        }
        Ok(())
    }
}

impl Regex {
    pub fn new(source: &str, icase: bool) -> Result<Regex, String> {
        let mut parser = Parser {
            chars: source.chars().collect(),
            pos: 0,
            groups: 0,
            classes: Vec::new(),
            icase,
        };
        let root = parser.parse_alt()?;
        if parser.pos != parser.chars.len() {
            return Err("unbalanced group".to_string());
        }
        let mut compiler = Compiler { prog: Vec::new() };
        compiler.emit(&root)?;
        compiler.prog.push(Inst::Match);
        let anchored = matches!(compiler.prog.first(), Some(Inst::Start));
        let class_ascii = parser
            .classes
            .iter()
            .map(|class| {
                (0u32..128).fold(0u128, |mask, b| {
                    if class.matches(char::from(b as u8), icase) {
                        mask | (1u128 << b)
                    } else {
                        mask
                    }
                })
            })
            .collect();
        let mut regex = Regex {
            prog: compiler.prog,
            classes: parser.classes,
            class_ascii,
            slots: (parser.groups + 1) * 2,
            icase,
            anchored,
            first_set: None,
            required: None,
            split_guard: Vec::new(),
            guards: Vec::new(),
        };
        regex.first_set = regex.compute_first_set(0);
        regex.required = regex.compute_required();
        regex.compute_guards();
        Ok(regex)
    }

    fn compute_guards(&mut self) {
        let mut split_guard = vec![0u16; self.prog.len()];
        let mut guards = Vec::new();
        for (pc, inst) in self.prog.iter().enumerate() {
            let Inst::Split(first, _) = inst else {
                continue;
            };
            let Some(set) = self.compute_first_set(*first) else {
                continue;
            };
            let Ok(index) = u16::try_from(guards.len() + 1) else {
                break;
            };
            guards.push(Guard {
                bits: set.bits,
                non_ascii: set.non_ascii,
            });
            split_guard[pc] = index;
        }
        self.split_guard = split_guard;
        self.guards = guards;
    }

    fn compute_first_set(&self, start: usize) -> Option<FirstSet> {
        let mut set = FirstSet {
            ascii: [false; 128],
            bits: 0,
            non_ascii: false,
        };
        let mut visited = vec![false; self.prog.len()];
        let mut pending = vec![start];
        while let Some(pc) = pending.pop() {
            if std::mem::replace(&mut visited[pc], true) {
                continue;
            }
            match &self.prog[pc] {
                Inst::Match | Inst::LookMatch | Inst::Backref(_) => return None,
                Inst::Single(single) => self.add_first(&mut set, *single),
                Inst::Rep { atom, min, .. } => {
                    self.add_first(&mut set, *atom);
                    if *min == 0 {
                        pending.push(pc + 1);
                    }
                }
                Inst::Split(a, b) => {
                    pending.push(*a);
                    pending.push(*b);
                }
                Inst::Jmp(target) => pending.push(*target),
                Inst::NegLook(after) => pending.push(*after),
                Inst::Save(_)
                | Inst::Start
                | Inst::End
                | Inst::WordBoundary
                | Inst::NotWordBoundary => pending.push(pc + 1),
            }
        }
        set.bits =
            set.ascii.iter().enumerate().fold(
                0u128,
                |mask, (i, on)| if *on { mask | (1u128 << i) } else { mask },
            );
        Some(set)
    }

    fn add_first(&self, set: &mut FirstSet, single: Single) {
        for b in 0u8..128 {
            if self.single_matches(single, b as char) {
                set.ascii[b as usize] = true;
            }
        }
        match single {
            Single::Char(c) => set.non_ascii |= !c.is_ascii(),
            Single::CharFold(c) => set.non_ascii |= !c.is_ascii(),
            Single::Any | Single::Class(_) => set.non_ascii = true,
        }
    }

    fn compute_required(&self) -> Option<Required> {
        let mut best = String::new();
        let mut best_fold = false;
        let mut cur = String::new();
        let mut cur_fold = false;
        let mut pc = 0;
        loop {
            match &self.prog[pc] {
                Inst::Single(Single::Char(c)) => cur.push(*c),
                Inst::Single(Single::CharFold(c)) => {
                    cur.push(*c);
                    cur_fold = true;
                }
                Inst::Save(_)
                | Inst::Start
                | Inst::End
                | Inst::WordBoundary
                | Inst::NotWordBoundary => {}
                Inst::Single(_) | Inst::Rep { .. } | Inst::NegLook(_) => {
                    if cur.chars().count() > best.chars().count() {
                        best = std::mem::take(&mut cur);
                        best_fold = cur_fold;
                    }
                    cur.clear();
                    cur_fold = false;
                    if let Inst::NegLook(after) = &self.prog[pc] {
                        pc = *after;
                        continue;
                    }
                }
                Inst::Split(..)
                | Inst::Jmp(_)
                | Inst::Backref(_)
                | Inst::Match
                | Inst::LookMatch => break,
            }
            pc += 1;
        }
        if cur.chars().count() > best.chars().count() {
            best = cur;
            best_fold = cur_fold;
        }
        if best.chars().count() < 2 {
            return None;
        }
        if best_fold {
            best.make_ascii_lowercase();
        }
        let mask = best
            .bytes()
            .filter(u8::is_ascii)
            .fold(0u128, |mask, b| mask | (1u128 << b));
        Some(Required {
            literal: best,
            fold: best_fold,
            mask,
        })
    }

    fn may_match(&self, text: &str, from: usize, line: Option<&LineMask>) -> bool {
        if let Some(line) = line {
            if let Some(first) = &self.first_set
                && !first.may_appear(line)
            {
                return false;
            }
            if let Some(required) = &self.required
                && !required.possible(line)
            {
                return false;
            }
        }
        if let Some(first) = &self.first_set {
            let ok = if self.anchored {
                first.allows_at(text, from)
            } else {
                first.next_start(text, from).is_some()
            };
            if !ok {
                return false;
            }
        }
        match &self.required {
            Some(required) => required.found_in(&text[from..]),
            None => true,
        }
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.is_match_inner(text, None)
    }

    pub fn is_match_masked(&self, text: &str, line: &LineMask) -> bool {
        self.is_match_inner(text, Some(line))
    }

    fn is_match_inner(&self, text: &str, line: Option<&LineMask>) -> bool {
        !EXCEEDED.get()
            && self.may_match(text, 0, line)
            && SCRATCH.with(|cell| self.search(text, 0, &mut cell.borrow_mut()).is_some())
    }

    pub fn captures(&self, text: &str) -> Option<Captures> {
        self.captures_from(text, 0)
    }

    pub fn captures_all(&self, text: &str) -> Vec<Captures> {
        let mut out = Vec::new();
        let mut from = 0;
        while from <= text.len() {
            let Some(caps) = self.captures_from(text, from) else {
                break;
            };
            from = if caps.end() == caps.start() {
                match text[caps.end()..].chars().next() {
                    Some(c) => caps.end() + c.len_utf8(),
                    None => text.len() + 1,
                }
            } else {
                caps.end()
            };
            out.push(caps);
        }
        out
    }

    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for caps in self.captures_all(text) {
            out.push_str(&text[last..caps.start()]);
            out.push_str(replacement);
            last = caps.end();
        }
        out.push_str(&text[last..]);
        out
    }

    fn captures_from(&self, text: &str, from: usize) -> Option<Captures> {
        if EXCEEDED.get() || !self.may_match(text, from, None) {
            return None;
        }
        SCRATCH.with(|cell| {
            let mut scratch = cell.borrow_mut();
            self.search(text, from, &mut scratch)?;
            Some(Captures {
                slots: scratch.slots.clone(),
            })
        })
    }

    fn search(&self, text: &str, from: usize, scratch: &mut Scratch) -> Option<(usize, usize)> {
        let mut budget = BUDGET.get();
        let found = self.search_with(text, from, scratch, &mut budget);
        BUDGET.set(budget);
        found
    }

    fn search_with(
        &self,
        text: &str,
        from: usize,
        scratch: &mut Scratch,
        budget: &mut u64,
    ) -> Option<(usize, usize)> {
        scratch.slots.clear();
        scratch.slots.resize(self.slots, NO_SLOT);
        scratch.stack.clear();
        let mut start = from;
        loop {
            if !self.anchored
                && let Some(first) = &self.first_set
            {
                start = first.next_start(text, start)?;
            }
            if *budget == 0 {
                EXCEEDED.set(true);
                return None;
            }
            if let Some(end) = self.run(
                text,
                0,
                start,
                &mut scratch.slots,
                &mut scratch.stack,
                budget,
            ) {
                scratch.slots[0] = start;
                scratch.slots[1] = end;
                return Some((start, end));
            }
            if self.anchored || start >= text.len() {
                return None;
            }
            start += text[start..].chars().next().map_or(1, char::len_utf8);
        }
    }

    #[inline(always)]
    fn single_matches(&self, single: Single, c: char) -> bool {
        match single {
            Single::Char(x) => c == x,
            Single::CharFold(x) => c.to_ascii_lowercase() == x,
            Single::Any => !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'),
            Single::Class(i) => {
                if c.is_ascii() {
                    (self.class_ascii[i] >> (c as u32)) & 1 == 1
                } else {
                    self.classes[i].matches(c, self.icase)
                }
            }
        }
    }

    fn run(
        &self,
        text: &str,
        start_pc: usize,
        start_pos: usize,
        slots: &mut [usize],
        stack: &mut Vec<Frame>,
        budget: &mut u64,
    ) -> Option<usize> {
        let base = stack.len();
        let mut pc = start_pc;
        let mut pos = start_pos;
        loop {
            if *budget == 0 {
                EXCEEDED.set(true);
                return None;
            }
            *budget -= 1;
            let ok = match &self.prog[pc] {
                Inst::Match | Inst::LookMatch => {
                    stack.truncate(base);
                    return Some(pos);
                }
                Inst::Single(single) => match char_at(text, pos) {
                    Some(c) if self.single_matches(*single, c) => {
                        pos += c.len_utf8();
                        pc += 1;
                        true
                    }
                    _ => false,
                },
                Inst::Rep { atom, min, max } => {
                    let mut p = pos;
                    let mut n = 0u32;
                    let mut min_pos = pos;
                    while n < *max {
                        if u64::from(n) >= *budget {
                            EXCEEDED.set(true);
                            *budget = 0;
                            return None;
                        }
                        let Some(c) = char_at(text, p) else {
                            break;
                        };
                        if !self.single_matches(*atom, c) {
                            break;
                        }
                        p += c.len_utf8();
                        n += 1;
                        if n == *min {
                            min_pos = p;
                        }
                    }
                    *budget = budget.saturating_sub(u64::from(n));
                    if n < *min {
                        false
                    } else {
                        if p > min_pos {
                            stack.push(Frame::Rep {
                                pc: pc + 1,
                                min_pos,
                                pos: p,
                            });
                        }
                        pos = p;
                        pc += 1;
                        true
                    }
                }
                Inst::Split(first, second) => {
                    let guard = self.split_guard[pc];
                    if guard != 0 && !self.guards[usize::from(guard) - 1].allows(char_at(text, pos))
                    {
                        pc = *second;
                    } else {
                        stack.push(Frame::Branch(*second, pos));
                        pc = *first;
                    }
                    true
                }
                Inst::Jmp(target) => {
                    pc = *target;
                    true
                }
                Inst::Save(slot) => {
                    stack.push(Frame::Cap(*slot, slots[*slot]));
                    slots[*slot] = pos;
                    pc += 1;
                    true
                }
                Inst::Start => {
                    pc += 1;
                    pos == 0
                }
                Inst::End => {
                    pc += 1;
                    pos == text.len()
                }
                Inst::WordBoundary => {
                    pc += 1;
                    boundary_at(text, pos)
                }
                Inst::NotWordBoundary => {
                    pc += 1;
                    !boundary_at(text, pos)
                }
                Inst::NegLook(after) => {
                    let matched = self.run(text, pc + 1, pos, slots, stack, budget).is_some();
                    pc = *after;
                    !matched
                }
                Inst::Backref(group) => {
                    let s = slots.get(group * 2).copied().unwrap_or(NO_SLOT);
                    let e = slots.get(group * 2 + 1).copied().unwrap_or(NO_SLOT);
                    if s == NO_SLOT || e == NO_SLOT {
                        pc += 1;
                        true
                    } else {
                        let len = e - s;
                        let hit = text.get(pos..pos + len).is_some_and(|candidate| {
                            if self.icase {
                                candidate.eq_ignore_ascii_case(&text[s..e])
                            } else {
                                candidate == &text[s..e]
                            }
                        });
                        if hit {
                            pos += len;
                            pc += 1;
                        }
                        hit
                    }
                }
            };
            if ok {
                continue;
            }
            loop {
                if stack.len() == base {
                    return None;
                }
                match stack.pop() {
                    None => return None,
                    Some(Frame::Cap(slot, old)) => slots[slot] = old,
                    Some(Frame::Branch(next_pc, next_pos)) => {
                        pc = next_pc;
                        pos = next_pos;
                        break;
                    }
                    Some(Frame::Rep {
                        pc: next_pc,
                        min_pos,
                        pos: cur,
                    }) => {
                        let prev = text[..cur].char_indices().next_back().map_or(0, |(i, _)| i);
                        if prev > min_pos {
                            stack.push(Frame::Rep {
                                pc: next_pc,
                                min_pos,
                                pos: prev,
                            });
                        }
                        pc = next_pc;
                        pos = prev;
                        break;
                    }
                }
            }
        }
    }
}

fn boundary_at(text: &str, pos: usize) -> bool {
    let before = text[..pos].chars().next_back().is_some_and(is_js_word);
    let after = text[pos..].chars().next().is_some_and(is_js_word);
    before != after
}

#[inline(always)]
fn char_at(text: &str, pos: usize) -> Option<char> {
    match text.as_bytes().get(pos) {
        Some(&b) if b < 128 => Some(char::from(b)),
        Some(_) => text[pos..].chars().next(),
        None => None,
    }
}
