//! The comment checker (design §32.x `feat/1b-hooks-3`; v1 ledger #39·#146).
//!
//! A pure judgement over the changes a host adapter extracted from one tool
//! call: the text a `Write`/`Edit` puts in a file, or an `apply_patch`
//! patch. Only *new* comments in source files are looked at; generated
//! artifacts, git internals, caches and host memory paths are out of scope
//! (#39). A comment is low-value when it restates the code, decorates, or
//! leaks what a comment must not carry (links, internal document numbers,
//! restated values, process notes) — the last group even next to a reason
//! word, and a reason line in a block does not shelter the rest of the
//! block (#146). The host channel that carries the findings is the hook's
//! business; nothing here reads the file system, a binding or a ledger.

use std::collections::BTreeMap;

/// One change of one tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// `path` becomes `new` where it held `old` (`""` for a whole write).
    Text {
        path: String,
        old: String,
        new: String,
    },
    /// An `apply_patch` patch (`*** Begin Patch` … `*** End Patch`).
    Patch(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// The most finding lines one report carries.
pub const MAX_FINDINGS: usize = 20;
/// The most bytes of one comment a finding line repeats.
pub const MAX_TEXT: usize = 200;
pub const HEADER: &str = "comment-checker: newly added low-value comments detected";
pub const GUIDANCE: &str = "Keep WHY, constraint, workaround, security, performance, concurrency, or public API comments; remove comments that only restate code.";
pub const WITHHELD: &str = "[comment withheld: secret_shaped]";

const CODE_EXTENSIONS: [&str; 13] = [
    "py", "java", "kt", "kts", "ts", "tsx", "js", "jsx", "swift", "css", "scss", "sass", "less",
];
const STYLESHEETS: [&str; 4] = ["css", "scss", "sass", "less"];
const EXCLUDED_PARTS: [&str; 8] = [
    ".git",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    "__pycache__",
    "node_modules",
    ".agent-flow-scratch",
];
const AGENT_FLOW_DIRS: [&str; 7] = [
    "cache", "caches", "index", "indexes", "logs", "memory", "runs",
];
const MEMORY_DIRS: [&str; 4] = [".claude", ".codex", ".omp", ".gemini"];
const MEMORY_NAMES: [&str; 2] = ["memory.json", "memory.md"];

const REASON_WORDS: [&str; 29] = [
    "why",
    "because",
    "reason",
    "contract",
    "public api",
    "api contract",
    "external",
    "platform",
    "workaround",
    "security",
    "permission",
    "privacy",
    "performance",
    "perf",
    "concurrency",
    "thread",
    "threading",
    "coroutine",
    "lifecycle",
    "recomposition",
    "hydration",
    "memoization",
    "mainactor",
    "availability",
    "regex",
    "regexp",
    "algorithm",
    "business rule",
    "domain rule",
];
const LOW_VALUE_STARTS: [&str; 33] = [
    "initialize",
    "initialise",
    "set",
    "sets",
    "assign",
    "assigns",
    "update",
    "updates",
    "create",
    "creates",
    "loop through",
    "iterate",
    "iterates",
    "render",
    "renders",
    "handle",
    "handles",
    "call",
    "calls",
    "return",
    "returns",
    "check",
    "checks",
    "validate",
    "validates",
    "parse",
    "parses",
    "get",
    "gets",
    "fetch",
    "fetches",
    "build",
    "builds",
];
const LOW_VALUE_MORE: [&str; 2] = ["convert", "converts"];
const DETAIL_WORDS: [&str; 9] = [
    "before", "after", "must", "requires", "required", "prevent", "avoid", "cannot", "until",
];
const TODO_WORDS: [&str; 3] = ["todo", "note", "fixme"];
const TODO_QUALIFIERS: [&str; 19] = [
    "why",
    "because",
    "after",
    "before",
    "when",
    "until",
    "blocked",
    "owner",
    "requires",
    "required",
    "must",
    "external",
    "platform",
    "workaround",
    "security",
    "performance",
    "concurrency",
    "lifecycle",
    "public api",
];
const TOOL_WORDS: [&str; 4] = ["figma", "notion", "confluence", "jira"];
const SLACK_TAILS: [&str; 8] = [
    "링크",
    "스레드",
    "채널",
    "메시지",
    "thread",
    "channel",
    "dm",
    "message",
];
const PUBLIC_PREFIXES: [&str; 18] = [
    "UTF", "ISO", "RFC", "SHA", "MD", "AES", "RSA", "HTTP", "IPV", "TLS", "SSL", "PEP", "PKCS",
    "API", "CVE", "IEEE", "ANSI", "ECMA",
];
const KOREAN_NOUNS: [&str; 15] = [
    "초기화",
    "설정",
    "생성",
    "반환",
    "호출",
    "처리",
    "추가",
    "삭제",
    "제거",
    "변환",
    "저장",
    "조회",
    "갱신",
    "적용",
    "연결",
];
const KOREAN_RESTATE_MAX_WORDS: usize = 3;

// --- character classes -----------------------------------------------------------------

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

/// Whether `phrase` occurs in `hay` with word boundaries on both sides
/// (the regex `\bphrase\b` for a phrase of word characters and spaces).
fn has_word(hay: &str, phrase: &str) -> bool {
    let mut from = 0;
    while let Some(at) = hay[from..].find(phrase) {
        let start = from + at;
        let end = start + phrase.len();
        let before = hay[..start].chars().next_back().is_none_or(|c| !is_word(c));
        let after = hay[end..].chars().next().is_none_or(|c| !is_word(c));
        if before && after {
            return true;
        }
        from = start + phrase.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn has_any_word(hay: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| has_word(hay, p))
}

/// `^\s*(phrase)\b` for one of `phrases`.
fn starts_with_word(hay: &str, phrases: &[&str]) -> bool {
    let hay = hay.trim_start();
    phrases
        .iter()
        .any(|p| hay.starts_with(p) && hay[p.len()..].chars().next().is_none_or(|c| !is_word(c)))
}

/// `a\s*b` somewhere in `hay`.
fn spaced(hay: &str, a: &str, b: &str) -> bool {
    let mut from = 0;
    while let Some(at) = hay[from..].find(a) {
        let rest = hay[from + at + a.len()..].trim_start();
        if rest.starts_with(b) {
            return true;
        }
        from += at + a.len();
    }
    false
}

// --- comment text --------------------------------------------------------------------

/// The comment without its markers (`//`, `#`, `/*`, `*`, `*/`).
fn strip_marker(line: &str) -> String {
    let mut stripped = line.trim();
    for prefix in ["/**", "/*"] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            stripped = rest.trim();
            break;
        }
    }
    if let Some(rest) = stripped.strip_suffix("*/") {
        stripped = rest.trim();
    }
    let mut cleaned: Vec<String> = Vec::new();
    for part in stripped.lines() {
        let mut part = part.trim();
        for prefix in ["///", "//", "###", "##", "#", "*/", "*"] {
            if let Some(rest) = part.strip_prefix(prefix) {
                part = rest.trim();
                break;
            }
        }
        cleaned.push(part.trim_end_matches(['*', '/']).trim().to_owned());
    }
    cleaned
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn raw_text(text: &str) -> String {
    collapse(&strip_marker(text))
}

fn normalize(text: &str) -> String {
    raw_text(text).to_lowercase()
}

// --- the judgement -----------------------------------------------------------------

fn section(n: &str) -> bool {
    let decor = |c: char| "-=_*#/".contains(c) || c.is_whitespace();
    let chars: Vec<char> = n.chars().collect();
    if chars.len() < 6 {
        return false;
    }
    chars.iter().all(|c| decor(*c))
        || (chars[..3].iter().all(|c| decor(*c))
            && chars[chars.len() - 3..].iter().all(|c| decor(*c)))
}

fn external_reference(n: &str) -> bool {
    if n.contains("https://") || n.contains("http://") || has_any_word(n, &TOOL_WORDS) {
        return true;
    }
    if n.contains("slack.com") || n.contains("슬랙") {
        return true;
    }
    let mut from = 0;
    while let Some(at) = n[from..].find("slack") {
        let start = from + at;
        let before = n[..start].chars().next_back().is_none_or(|c| !is_word(c));
        let rest = n[start + 5..].trim_start();
        if before && SLACK_TAILS.iter().any(|t| rest.starts_with(t)) {
            return true;
        }
        from = start + 5;
    }
    false
}

/// An internal document number `ABC-12`, `PAY-OPS-123` (raw case): the
/// first segment is two or more capitals, a later all-digit segment has at
/// least two digits and ends at a word boundary; a public standard prefix
/// is part of a name, not a reference.
fn document_number(raw: &str) -> bool {
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || !is_word(chars[i - 1]);
        if !(boundary && chars[i].is_ascii_uppercase()) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < chars.len()
            && (chars[end].is_ascii_uppercase() || chars[end].is_ascii_digit() || chars[end] == '-')
        {
            end += 1;
        }
        let run: String = chars[i..end].iter().collect();
        let after = chars.get(end).copied();
        let segments: Vec<&str> = run.split('-').collect();
        let first = segments[0];
        if first.len() >= 2 && first.chars().all(|c| c.is_ascii_uppercase()) {
            let mut ok = false;
            for k in 1..segments.len() {
                let seg = segments[k];
                if seg.is_empty() {
                    break;
                }
                if seg.len() >= 2 && seg.chars().all(|c| c.is_ascii_digit()) {
                    let last = k == segments.len() - 1;
                    if !last || after.is_none_or(|c| !is_word(c)) {
                        ok = true;
                        break;
                    }
                }
            }
            if ok && !PUBLIC_PREFIXES.contains(&first) {
                return true;
            }
        }
        i = end.max(i + 1);
    }
    false
}

fn value_token(n: &str) -> bool {
    let chars: Vec<char> = n.chars().collect();
    let word_after = |at: usize| chars.get(at).is_some_and(|c| is_word(*c));
    for (i, c) in chars.iter().enumerate() {
        match c {
            '#' => {
                let run = chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_hexdigit())
                    .count();
                if (3..=8).contains(&run) && !word_after(i + 1 + run) {
                    return true;
                }
            }
            'r' if i == 0 || !is_word(chars[i - 1]) => {
                let rest: String = chars[i..].iter().collect();
                let body = rest
                    .strip_prefix("rgba(")
                    .or_else(|| rest.strip_prefix("rgb("));
                if let Some(body) = body {
                    let inner: String = body
                        .chars()
                        .take_while(|c| {
                            c.is_ascii_digit() || c.is_whitespace() || ".,%".contains(*c)
                        })
                        .collect();
                    if !inner.is_empty() && body[inner.len()..].starts_with(')') {
                        return true;
                    }
                }
            }
            d if d.is_ascii_digit() && (i == 0 || !is_word(chars[i - 1])) => {
                let mut j = i;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let arrow = if chars.get(j) == Some(&'-') && chars.get(j + 1) == Some(&'>') {
                    2
                } else if chars.get(j) == Some(&'→') {
                    1
                } else {
                    0
                };
                if arrow == 0 {
                    continue;
                }
                j += arrow;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let digits = chars[j..].iter().take_while(|c| c.is_ascii_digit()).count();
                if digits > 0 && !word_after(j + digits) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// A Korean policy sentence ends in a predicate (`…다.`, `…요`, `말 것`).
fn korean_sentence_end(n: &str) -> bool {
    let t = n.trim_end();
    let t = t.strip_suffix(['.', '!', '?']).unwrap_or(t).trim_end();
    ["다", "요", "음", "함", "됨"]
        .iter()
        .any(|e| t.ends_with(e))
        || t.strip_suffix("것")
            .is_some_and(|r| r.trim_end().ends_with('말'))
}

fn restates_value(n: &str) -> bool {
    value_token(n) && !korean_sentence_end(n)
}

/// A short comment ending in a nominalised verb restates the next line.
fn korean_restatement(n: &str) -> bool {
    let t = n.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    KOREAN_NOUNS.iter().any(|noun| {
        t.strip_suffix(noun)
            .is_some_and(|before| before.chars().next_back().is_none_or(|c| !is_hangul(c)))
    })
}

fn process_note(n: &str) -> bool {
    if n.contains("temp-test") || n.contains("요청대로") || n.contains("원복") {
        return true;
    }
    if spaced(n, "[", "temp")
        || spaced(n, "리뷰", "반영")
        || spaced(n, "되돌리지", "말")
        || spaced(n, "재노출", "시")
        || spaced(n, "배포", "예정")
    {
        return true;
    }
    // `\d+\s*월\s*배포`
    for (at, c) in n.char_indices() {
        let rest = &n[at + c.len_utf8()..];
        if c.is_ascii_digit()
            && !rest.starts_with(|d: char| d.is_ascii_digit())
            && rest
                .trim_start()
                .strip_prefix('월')
                .is_some_and(|after| after.trim_start().starts_with("배포"))
        {
            return true;
        }
    }
    // `(작성자|담당자)\s*[:：]\s*\S`
    for who in ["작성자", "담당자"] {
        let mut from = 0;
        while let Some(at) = n[from..].find(who) {
            let rest = n[from + at + who.len()..].trim_start();
            if let Some(tail) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('：'))
                && !tail.trim_start().is_empty()
            {
                return true;
            }
            from += at + who.len();
        }
    }
    false
}

/// What no reason word excuses: references, values, process notes and
/// short Korean restatements.
fn leaks_regardless_of_reason(text: &str) -> bool {
    let n = normalize(text);
    if n.is_empty() {
        return false;
    }
    external_reference(&n)
        || document_number(&raw_text(text))
        || restates_value(&n)
        || process_note(&n)
        || (korean_restatement(&n) && n.split_whitespace().count() <= KOREAN_RESTATE_MAX_WORDS)
}

fn unqualified_todo(text: &str) -> bool {
    let n = normalize(text);
    if !starts_with_word(&n, &TODO_WORDS) {
        return false;
    }
    let t = n.trim_start();
    let word = TODO_WORDS
        .iter()
        .find(|w| t.starts_with(**w))
        .expect("matched");
    let rest = &t[word.len()..];
    let after = rest.trim_start();
    if after.starts_with('(')
        && let Some(close) = after[1..].find(')')
        && close > 0
    {
        return false;
    }
    let body = after.strip_prefix(':').unwrap_or(after).trim_start();
    !has_any_word(body, &TODO_QUALIFIERS)
}

fn low_value_start(n: &str) -> bool {
    starts_with_word(n, &LOW_VALUE_STARTS) || starts_with_word(n, &LOW_VALUE_MORE)
}

pub fn is_low_value(text: &str) -> bool {
    let n = normalize(text);
    if n.is_empty() {
        return false;
    }
    if section(&n) || leaks_regardless_of_reason(text) {
        return true;
    }
    if has_any_word(&n, &REASON_WORDS) {
        return false;
    }
    if unqualified_todo(text) {
        return true;
    }
    if has_any_word(&n, &DETAIL_WORDS) {
        return false;
    }
    low_value_start(&n)
}

fn generic_low_value(text: &str) -> bool {
    let n = normalize(text);
    if n.is_empty() || has_any_word(&n, &REASON_WORDS) || has_any_word(&n, &DETAIL_WORDS) {
        return false;
    }
    if !low_value_start(&n) {
        return false;
    }
    n.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .filter(|w| !w.is_empty())
        .count()
        <= 3
}

/// Inside a block that states a reason, only what no reason excuses (#146).
fn checked_in_reason_block(text: &str) -> bool {
    let n = normalize(text);
    section(&n)
        || leaks_regardless_of_reason(text)
        || unqualified_todo(text)
        || generic_low_value(text)
}

// --- paths ------------------------------------------------------------------------------

fn suffix(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    match name.rfind('.') {
        Some(at) if at > 0 => name[at + 1..].to_lowercase(),
        _ => String::new(),
    }
}

fn excluded(path: &str) -> bool {
    let parts: Vec<String> = path
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .map(str::to_lowercase)
        .collect();
    if parts.iter().any(|p| EXCLUDED_PARTS.contains(&p.as_str())) {
        return true;
    }
    if parts
        .last()
        .is_some_and(|p| MEMORY_NAMES.contains(&p.as_str()))
    {
        return true;
    }
    parts.windows(2).any(|w| {
        (w[0] == ".agent-flow" && AGENT_FLOW_DIRS.contains(&w[1].as_str()))
            || (MEMORY_DIRS.contains(&w[0].as_str()) && w[1] == "memory")
    })
}

pub fn in_scope(path: &str) -> bool {
    !excluded(path) && CODE_EXTENSIONS.contains(&suffix(path).as_str())
}

// --- the scanner ---------------------------------------------------------------------

fn starts_at(chars: &[char], at: usize, pat: &str) -> bool {
    pat.chars()
        .enumerate()
        .all(|(k, p)| chars.get(at + k) == Some(&p))
}

fn find_from(chars: &[char], from: usize, pat: &str) -> Option<usize> {
    (from..chars.len()).find(|i| starts_at(chars, *i, pat))
}

fn url_end(chars: &[char], start: usize) -> usize {
    let mut i = start;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
        } else if c == ')' {
            return i + 1;
        }
        i += 1;
    }
    chars.len()
}

fn regex_start(chars: &[char], at: usize, ext: &str) -> bool {
    if !matches!(ext, "js" | "jsx" | "ts" | "tsx") || chars[at] != '/' {
        return false;
    }
    if starts_at(chars, at, "//") || starts_at(chars, at, "/*") {
        return false;
    }
    let previous = chars[..at].iter().rev().find(|c| !c.is_whitespace());
    previous.is_none_or(|c| "=({[,!:?;|&".contains(*c))
}

/// `(line, comment text)` of every comment of `text` in `path` (numbered
/// from `start`); with `allowed`, only those lines.
fn comments(
    text: &str,
    path: &str,
    start: usize,
    allowed: Option<&[usize]>,
) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let ext = suffix(path);
    let stylesheet = STYLESHEETS.contains(&ext.as_str());
    let line_comments = ext != "css";
    let hash = matches!(ext.as_str(), "py" | "sh" | "yaml" | "yml") || path.is_empty();
    let take = |line: usize| allowed.is_none_or(|a| a.contains(&line));
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = start;
    let mut quote: Option<char> = None;
    let mut triple: Option<&str> = None;
    let mut escaped = false;
    let mut in_regex = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            escaped = false;
            i += 1;
            continue;
        }
        if let Some(t) = triple {
            if starts_at(&chars, i, t) {
                i += 3;
                triple = None;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if in_regex {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '/' {
                in_regex = false;
            }
            i += 1;
            continue;
        }
        if stylesheet
            && (i == 0 || !(is_word(chars[i - 1]) || chars[i - 1] == '-'))
            && chars.len() >= i + 4
            && chars[i..i + 4].iter().collect::<String>().to_lowercase() == "url("
        {
            let end = url_end(&chars, i + 4);
            line += chars[i..end].iter().filter(|c| **c == '\n').count();
            i = end;
            continue;
        }
        if !stylesheet && (starts_at(&chars, i, "'''") || starts_at(&chars, i, "\"\"\"")) {
            triple = Some(if c == '\'' { "'''" } else { "\"\"\"" });
            i += 3;
            continue;
        }
        if matches!(c, '\'' | '"' | '`') {
            quote = Some(c);
            i += 1;
            continue;
        }
        if regex_start(&chars, i, &ext) {
            in_regex = true;
            i += 1;
            continue;
        }
        if (c == '#' && hash) || (line_comments && starts_at(&chars, i, "//")) {
            let end = find_from(&chars, i, "\n").unwrap_or(chars.len());
            if take(line) {
                out.push((
                    line,
                    strip_marker(&chars[i..end].iter().collect::<String>()),
                ));
            }
            i = end;
            continue;
        }
        if starts_at(&chars, i, "/*") {
            let end = find_from(&chars, i + 2, "*/").map_or(chars.len(), |e| e + 2);
            let block: String = chars[i..end].iter().collect();
            let reason = has_any_word(&normalize(&block), &REASON_WORDS);
            for (offset, part) in block.split('\n').enumerate() {
                let current = line + offset;
                if take(current) {
                    let cleaned = strip_marker(part);
                    if reason && !checked_in_reason_block(&cleaned) {
                        continue;
                    }
                    out.push((current, cleaned));
                }
            }
            line += block.matches('\n').count();
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

fn check_text(path: &str, old: &str, new: &str) -> Vec<Finding> {
    if !in_scope(path) || new.is_empty() {
        return Vec::new();
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (_, text) in comments(old, path, 1, None) {
        *seen.entry(normalize(&text)).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for (line, text) in comments(new, path, 1, None) {
        let key = normalize(&text);
        if let Some(count) = seen.get_mut(&key)
            && *count > 0
        {
            *count -= 1;
            continue;
        }
        if is_low_value(&text) {
            out.push(Finding {
                path: path.to_owned(),
                line,
                text,
            });
        }
    }
    out
}

fn hunk_start(header: &str) -> usize {
    let Some(at) = header.find('+') else {
        return 0;
    };
    let digits: String = header[at + 1..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse::<usize>().map_or(0, |n| n.saturating_sub(1))
}

fn check_patch(patch: &str) -> Vec<Finding> {
    struct Hunk {
        lines: Vec<String>,
        added: Vec<usize>,
        start: usize,
    }
    let mut out = Vec::new();
    let mut file = String::new();
    let mut number = 0usize;
    let mut hunk = Hunk {
        lines: Vec::new(),
        added: Vec::new(),
        start: 0,
    };
    let flush = |file: &str, hunk: &mut Hunk, out: &mut Vec<Finding>| {
        if !file.is_empty() && !hunk.lines.is_empty() {
            let text = hunk.lines.join("\n");
            for (line, comment) in comments(&text, file, hunk.start, Some(&hunk.added)) {
                if is_low_value(&comment) {
                    out.push(Finding {
                        path: file.to_owned(),
                        line,
                        text: comment,
                    });
                }
            }
            hunk.start = 0;
        }
        hunk.lines.clear();
        hunk.added.clear();
    };
    for raw in patch.lines() {
        if let Some(path) = raw
            .strip_prefix("*** Add File: ")
            .or_else(|| raw.strip_prefix("*** Update File: "))
        {
            flush(&file, &mut hunk, &mut out);
            file = path.trim().to_owned();
            number = 0;
            continue;
        }
        if file.is_empty() || !in_scope(&file) {
            continue;
        }
        if raw.starts_with("@@") {
            flush(&file, &mut hunk, &mut out);
            number = hunk_start(raw);
            hunk.start = number + 1;
            continue;
        }
        if let Some(added) = raw.strip_prefix('+').filter(|_| !raw.starts_with("+++")) {
            number += 1;
            if hunk.lines.is_empty() {
                hunk.start = number;
            }
            hunk.lines.push(added.to_owned());
            hunk.added.push(number);
            continue;
        }
        if let Some(context) = raw.strip_prefix(' ') {
            number += 1;
            if hunk.lines.is_empty() {
                hunk.start = number;
            }
            hunk.lines.push(context.to_owned());
            continue;
        }
        if raw.starts_with('-') {
            continue;
        }
        flush(&file, &mut hunk, &mut out);
    }
    flush(&file, &mut hunk, &mut out);
    out
}

/// Every new low-value comment the changes add, in order.
pub fn check(changes: &[Change]) -> Vec<Finding> {
    let mut out = Vec::new();
    for change in changes {
        match change {
            Change::Text { path, old, new } => out.extend(check_text(path, old, new)),
            Change::Patch(patch) => out.extend(check_patch(patch)),
        }
    }
    out
}

/// The report the host channel carries (`None`: nothing found). A comment
/// that looks like a secret is not repeated; each text is cut at a
/// character boundary.
pub fn report(findings: &[Finding], secret: impl Fn(&str) -> bool) -> Option<String> {
    if findings.is_empty() {
        return None;
    }
    let mut out = format!("{HEADER}\n");
    for f in findings.iter().take(MAX_FINDINGS) {
        let shown = if secret(&f.text) || secret(&f.path) {
            WITHHELD.to_owned()
        } else {
            let mut end = f.text.len().min(MAX_TEXT);
            while !f.text.is_char_boundary(end) {
                end -= 1;
            }
            let text = &f.text[..end];
            let mut one: String = text
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            if end < f.text.len() {
                one.push('…');
            }
            one
        };
        let path: String = f
            .path
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        out.push_str(&format!("- {path}:{}: {shown}\n", f.line));
    }
    out.push_str(GUIDANCE);
    out.push('\n');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn low(text: &str) -> bool {
        is_low_value(text)
    }

    #[test]
    fn restating_and_decorating_comments_are_low_value() {
        for text in [
            "# Initialize value",
            "// Loop through items",
            "// ----- helpers -----",
            "// TODO: avoid",
            "# 값 초기화",
            "// see https://example.invalid",
            "// tracked in PAY-1234",
            "// color #ff0000",
            "// 1 -> 2",
            "// rgba(0, 0, 0, 0.5)",
            "// 리뷰 반영",
            "// 3월 배포",
            "// 작성자: kim",
            "// slack thread from yesterday",
        ] {
            assert!(low(text), "{text}");
        }
    }

    #[test]
    fn reasons_constraints_and_public_names_are_kept() {
        for text in [
            "# Why: the upstream API returns stale rows",
            "// TODO(alice): remove after API v2 ships.",
            "# Update the cache before the lock is released",
            "# 이 값은 다시 보내기 전에 기다리는 시간이다",
            "// RFC-7231 says 429 carries Retry-After",
            "// UTF-8 only",
            "// the slack in the schedule absorbs retries",
            "// #ff0000 은 경고 색으로 쓴다.",
            "// TODO: remove when the platform ships",
            "// 재생성",
        ] {
            assert!(!low(text), "{text}");
        }
    }

    #[test]
    fn scope_excludes_generated_git_and_memory_paths() {
        assert!(in_scope("src/demo.py") && in_scope("Sample.java") && in_scope("a.SCSS"));
        for path in [
            ".git/x.py",
            ".agent-flow/runs/a/b.py",
            ".claude/memory/m.py",
            "a/node_modules/b.js",
            "x/memory.json",
            ".agent-flow-scratch/n.py",
            r"C:\.git\x.py",
            "README.md",
            "noext",
        ] {
            assert!(!in_scope(path), "{path}");
        }
    }

    #[test]
    fn literals_regexes_and_urls_are_not_comments() {
        let found = |path: &str, text: &str| {
            check(&[Change::Text {
                path: path.into(),
                old: String::new(),
                new: text.into(),
            }])
        };
        assert!(found("a.py", "x = '# Set value'\n").is_empty());
        assert!(found("a.py", "d = \"\"\"\n# Set value\n\"\"\"\n").is_empty());
        assert!(found("a.js", "const r = /\\/\\/ Set value/;\n").is_empty());
        assert!(found("a.css", "a { b: url(https://x.invalid/a.png); }\n").is_empty());
        assert!(
            found(
                "a.css",
                "a { b: url(\"x)y\"); } /* see https://x.invalid */\n"
            )
            .len()
                == 1
        );
        assert_eq!(found("a.ts", "const a = 1; // Set a\n")[0].line, 1);
    }

    #[test]
    fn a_reason_block_shelters_only_lines_without_leaks() {
        let found = check(&[Change::Text {
            path: "a.ts".into(),
            old: String::new(),
            new: "/*\n * Why: capped because of rate limits.\n * see JIRA-77\n * Set things\n */\n"
                .into(),
        }]);
        let texts: Vec<&str> = found.iter().map(|f| f.text.as_str()).collect();
        assert_eq!(texts, ["see JIRA-77", "Set things"]);
        assert_eq!(found[0].line, 3);
    }

    #[test]
    fn patches_judge_added_lines_with_context_state() {
        let patch = "*** Begin Patch\n*** Update File: src/a.py\n@@ -1,2 +10,3 @@\n doc = \"\"\"\n+# Set value\n \"\"\"\n+# Set other\n*** End Patch\n";
        let found = check(&[Change::Patch(patch.into())]);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].line, found[0].text.as_str()), (13, "Set other"));
    }

    #[test]
    fn the_report_caps_lines_and_withholds_secrets() {
        let findings: Vec<Finding> = (0..25)
            .map(|i| Finding {
                path: "a.py".into(),
                line: i,
                text: if i == 0 {
                    "x".repeat(300)
                } else {
                    "Set".into()
                },
            })
            .collect();
        let text = report(&findings, |s| s == "Set").expect("report");
        assert!(text.starts_with(HEADER) && text.ends_with(&format!("{GUIDANCE}\n")));
        assert_eq!(text.matches("\n- a.py:").count(), MAX_FINDINGS);
        assert!(text.contains(&format!("{}…", "x".repeat(MAX_TEXT))));
        assert!(text.contains(WITHHELD));
        assert_eq!(report(&[], |_| false), None);
    }
}
