use super::jstext::{has_control_char, nfc, split_lines, trim, trim_start};
use super::patterns::js_re;
use super::{JsNumber, RuleId, jsre};

js_re!(
    HUNK_HEADER_RE,
    r##"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@"##
);
js_re!(DRIVE_LETTER_RE, r##"^[A-Za-z]:/"##);

const CONTEXT_LIMIT: usize = 16;
pub const MAX_DIFF_LINES: usize = 1_000_000;

pub struct AddedLine<'a> {
    pub line: JsNumber,
    pub content: &'a str,
    pub ctx_start: usize,
    pub ctx_len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HunkKind {
    HunkStart,
    Context,
    Added,
    Removed,
}

pub struct HunkEvent<'a> {
    pub kind: HunkKind,
    pub line: JsNumber,
    pub content: &'a str,
}

pub struct DiffFile<'a> {
    pub context_pool: Vec<&'a str>,
    pub path: String,
    pub previous_path: Option<String>,
    pub deleted: bool,
    pub added: bool,
    pub renamed: bool,
    pub symlink: bool,
    pub mode_changed_to_symlink: bool,
    pub added_lines: Vec<AddedLine<'a>>,
    pub removed_lines: Vec<&'a str>,
    pub hunk_lines: Vec<&'a str>,
    pub hunk_events: Vec<HunkEvent<'a>>,
}

impl<'a> DiffFile<'a> {
    fn new(path: String, previous_path: Option<String>, renamed: bool) -> DiffFile<'a> {
        DiffFile {
            context_pool: Vec::new(),
            path,
            previous_path,
            deleted: false,
            added: false,
            renamed,
            symlink: false,
            mode_changed_to_symlink: false,
            added_lines: Vec::new(),
            removed_lines: Vec::new(),
            hunk_lines: Vec::new(),
            hunk_events: Vec::new(),
        }
    }
}

pub struct ParseIssue {
    pub rule_id: RuleId,
    pub file: String,
    pub line: JsNumber,
    pub message: String,
}

pub struct ParsedDiff<'a> {
    pub files: Vec<DiffFile<'a>>,
    pub issues: Vec<ParseIssue>,
}

fn single_char_escape(c: u16) -> Option<u8> {
    match u8::try_from(c).ok()? {
        b'"' => Some(0x22),
        b'\\' => Some(0x5c),
        b't' => Some(0x09),
        b'n' => Some(0x0a),
        b'r' => Some(0x0d),
        b'b' => Some(0x08),
        b'f' => Some(0x0c),
        b'v' => Some(0x0b),
        b'a' => Some(0x07),
        _ => None,
    }
}

fn is_octal_unit(c: Option<&u16>) -> bool {
    c.is_some_and(|u| (u16::from(b'0')..=u16::from(b'7')).contains(u))
}

fn push_unit_utf8(bytes: &mut Vec<u8>, unit: u16) {
    match char::from_u32(u32::from(unit)) {
        Some(c) => {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        None => bytes.extend_from_slice(&[0xEF, 0xBF, 0xBD]),
    }
}

pub fn unquote_git_path(raw: &str) -> String {
    let trimmed = trim(raw);
    if !(trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"')) {
        return trimmed.to_string();
    }
    let inner: Vec<u16> = trimmed[1..trimmed.len() - 1].encode_utf16().collect();
    let mut bytes: Vec<u8> = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        let ch = inner[i];
        if ch == u16::from(b'\\') && i + 1 < inner.len() {
            let next = inner[i + 1];
            if is_octal_unit(Some(&next))
                && is_octal_unit(inner.get(i + 2))
                && is_octal_unit(inner.get(i + 3))
            {
                let value = ((next - u16::from(b'0')) << 6)
                    | ((inner[i + 2] - u16::from(b'0')) << 3)
                    | (inner[i + 3] - u16::from(b'0'));
                bytes.push((value & 0xff) as u8);
                i += 4;
                continue;
            }
            if let Some(mapped) = single_char_escape(next) {
                bytes.push(mapped);
                i += 2;
                continue;
            }
        }
        push_unit_utf8(&mut bytes, ch);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn normalize_repo_path(raw: &str, strip_diff_prefix: bool) -> Option<String> {
    let without_timestamp = raw.split('\t').next().unwrap_or("");
    let unquoted = unquote_git_path(without_timestamp);
    let normalized = nfc(&unquoted);
    if normalized.is_empty() || has_control_char(&normalized) {
        return None;
    }
    let slashed = normalized.replace('\\', "/");
    let stripped = if strip_diff_prefix && (slashed.starts_with("a/") || slashed.starts_with("b/"))
    {
        &slashed[2..]
    } else {
        &slashed[..]
    };
    let mut stack: Vec<&str> = Vec::new();
    for part in stripped.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            stack.pop()?;
            continue;
        }
        stack.push(part);
    }
    if stack.is_empty() || normalized.starts_with('/') || DRIVE_LETTER_RE.is_match(&slashed) {
        return None;
    }
    Some(stack.join("/"))
}

fn read_quoted_token(text: &str, start: usize) -> Option<(&str, usize)> {
    let mut iter = text[start + 1..].char_indices();
    while let Some((offset, c)) = iter.next() {
        let i = start + 1 + offset;
        if c == '\\' {
            iter.next();
            continue;
        }
        if c == '"' {
            return Some((&text[start..=i], i + 1));
        }
    }
    None
}

pub struct GitHeader<'a> {
    pub old_path: &'a str,
    pub new_path: &'a str,
}

pub fn parse_diff_git_header(line: &str) -> Option<GitHeader<'_>> {
    let rest = trim(&line["diff --git ".len()..]);
    if rest.is_empty() {
        return None;
    }
    if rest.starts_with('"') {
        let (first, next_index) = read_quoted_token(rest, 0)?;
        let after = trim_start(&rest[next_index..]);
        if after.is_empty() {
            return None;
        }
        if after.starts_with('"') {
            let (second, second_next) = read_quoted_token(after, 0)?;
            if !trim(&after[second_next..]).is_empty() {
                return None;
            }
            return Some(GitHeader {
                old_path: first,
                new_path: second,
            });
        }
        return Some(GitHeader {
            old_path: first,
            new_path: after,
        });
    }
    if let Some(idx) = rest.find(" \"b/")
        && idx > 0
        && let Some((second, next)) = read_quoted_token(rest, idx + 1)
        && trim(&rest[next..]).is_empty()
    {
        return Some(GitHeader {
            old_path: &rest[..idx],
            new_path: second,
        });
    }
    let splits: Vec<usize> = rest.match_indices(" b/").map(|(i, _)| i).collect();
    if splits.len() == 1 {
        let idx = splits[0];
        return Some(GitHeader {
            old_path: &rest[..idx],
            new_path: &rest[idx + 1..],
        });
    }
    for idx in splits {
        let left = &rest[..idx];
        let right = &rest[idx + 1..];
        if left.starts_with("a/") && left[2..] == right[2..] {
            return Some(GitHeader {
                old_path: left,
                new_path: right,
            });
        }
    }
    let parts: Vec<&str> = rest
        .split(super::jstext::is_js_space)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() == 2 {
        return Some(GitHeader {
            old_path: parts[0],
            new_path: parts[1],
        });
    }
    None
}

fn number(text: &str) -> f64 {
    text.parse::<f64>().unwrap_or(0.0)
}

fn as_line(value: f64) -> JsNumber {
    JsNumber::new(value)
}

fn nonzero_line(value: f64) -> JsNumber {
    if value == 0.0 {
        JsNumber::new(1.0)
    } else {
        as_line(value)
    }
}

struct State<'a> {
    files: Vec<DiffFile<'a>>,
    issues: Vec<ParseIssue>,
    current: Option<usize>,
    current_new_line: f64,
    old_remaining: f64,
    new_remaining: f64,
    saw_hunk: bool,
    ctx_len: usize,
    orphan: Vec<&'a str>,
}

impl<'a> State<'a> {
    fn push_context(&mut self, text: &'a str) {
        match self.current {
            Some(i) => self.files[i].context_pool.push(text),
            None => {
                self.orphan.push(text);
                if self.orphan.len() > CONTEXT_LIMIT {
                    self.orphan.remove(0);
                }
            }
        }
        self.ctx_len = (self.ctx_len + 1).min(CONTEXT_LIMIT);
    }

    fn context_tail(&self) -> Vec<&'a str> {
        let pool = match self.current {
            Some(i) => &self.files[i].context_pool,
            None => &self.orphan,
        };
        pool[pool.len() - self.ctx_len.min(pool.len())..].to_vec()
    }

    fn fail(&mut self, rule_id: RuleId, file: String, line: impl Into<JsNumber>, message: &str) {
        jsre::count_item(super::MAX_VIOLATIONS);
        self.issues.push(ParseIssue {
            rule_id,
            file,
            line: line.into(),
            message: message.to_string(),
        });
    }

    fn current_path(&self) -> String {
        match self.current {
            Some(i) => self.files[i].path.clone(),
            None => "<diff>".to_string(),
        }
    }

    fn fail_in_current(&mut self, message: &str) {
        let file = self.current_path();
        let line = nonzero_line(self.current_new_line);
        self.fail(RuleId::InvalidDiffFormat, file, line, message);
    }

    fn start_file(&mut self, mut file: DiffFile<'a>) {
        file.context_pool = self.context_tail();
        self.orphan.clear();
        self.files.push(file);
        self.current = Some(self.files.len() - 1);
    }

    fn in_hunk(&mut self, raw: &'a str) -> bool {
        if raw.starts_with("diff --git ") {
            self.fail_in_current("Truncated diff hunk encountered before next file header");
            self.old_remaining = 0.0;
            self.new_remaining = 0.0;
            return false;
        }
        if let Some(text) = raw.strip_prefix('+') {
            let text: &'a str = text;
            let line = as_line(self.current_new_line);
            if let Some(i) = self.current {
                let file = &mut self.files[i];
                let ctx_len = self.ctx_len.min(file.context_pool.len());
                let ctx_start = file.context_pool.len() - ctx_len;
                file.added_lines.push(AddedLine {
                    line,
                    content: text,
                    ctx_start,
                    ctx_len,
                });
                file.hunk_lines.push(text);
                file.hunk_events.push(HunkEvent {
                    kind: HunkKind::Added,
                    line,
                    content: text,
                });
            }
            self.push_context(text);
            self.current_new_line += 1.0;
            self.new_remaining = (self.new_remaining - 1.0).max(0.0);
            return true;
        }
        if let Some(text) = raw.strip_prefix('-') {
            let text: &'a str = text;
            let line = nonzero_line(self.current_new_line);
            if let Some(i) = self.current {
                let file = &mut self.files[i];
                file.removed_lines.push(text);
                file.hunk_lines.push(text);
                file.hunk_events.push(HunkEvent {
                    kind: HunkKind::Removed,
                    line,
                    content: text,
                });
            }
            self.old_remaining = (self.old_remaining - 1.0).max(0.0);
            return true;
        }
        if raw.starts_with(' ') || raw.is_empty() {
            let text: &'a str = raw.strip_prefix(' ').unwrap_or("");
            let line = as_line(self.current_new_line);
            if let Some(i) = self.current {
                let file = &mut self.files[i];
                file.hunk_lines.push(text);
                file.hunk_events.push(HunkEvent {
                    kind: HunkKind::Context,
                    line,
                    content: text,
                });
            }
            self.push_context(text);
            self.current_new_line += 1.0;
            self.old_remaining = (self.old_remaining - 1.0).max(0.0);
            self.new_remaining = (self.new_remaining - 1.0).max(0.0);
            return true;
        }
        if raw.starts_with('\\') {
            return true;
        }
        self.fail_in_current("Unexpected line inside diff hunk");
        self.old_remaining = 0.0;
        self.new_remaining = 0.0;
        false
    }

    fn diff_git_line(&mut self, raw: &str) {
        self.current_new_line = 0.0;
        self.saw_hunk = false;
        self.ctx_len = 0;
        self.orphan.clear();
        let Some(header) = parse_diff_git_header(raw) else {
            self.current = None;
            self.fail(
                RuleId::InvalidDiffPath,
                "<diff>".to_string(),
                1,
                "Malformed diff --git header",
            );
            return;
        };
        let old_norm = normalize_repo_path(header.old_path, true);
        let new_norm = normalize_repo_path(header.new_path, true);
        let (Some(old_path), Some(new_path)) = (old_norm, new_norm) else {
            self.current = None;
            self.fail(
                RuleId::InvalidDiffPath,
                header.new_path.to_string(),
                1,
                "Diff header contains invalid or traversing path",
            );
            return;
        };
        let renamed = old_path != new_path;
        let previous = renamed.then_some(old_path);
        self.start_file(DiffFile::new(new_path, previous, renamed));
    }

    fn rename_line(&mut self, raw: &str, is_from: bool) {
        let rest = &raw[if is_from { 12 } else { 10 }..];
        let Some(path) = normalize_repo_path(rest, false) else {
            let which = if is_from { "rename from" } else { "rename to" };
            self.fail(
                RuleId::InvalidDiffPath,
                trim(rest).to_string(),
                1,
                &format!("Diff {which} contains invalid or traversing path"),
            );
            return;
        };
        if let Some(i) = self.current {
            let file = &mut self.files[i];
            if is_from {
                file.previous_path = Some(path);
            } else {
                file.path = path;
            }
            file.renamed = true;
        }
    }

    fn marker_line(&mut self, raw: &str) {
        let is_plus = raw.starts_with("+++ ");
        let target = trim(&raw[4..]);
        if target == "/dev/null" {
            if let Some(i) = self.current {
                if is_plus {
                    self.files[i].deleted = true;
                } else {
                    self.files[i].added = true;
                }
            }
            return;
        }
        let Some(path) = normalize_repo_path(target, true) else {
            let which = if is_plus { "+++" } else { "---" };
            self.fail(
                RuleId::InvalidDiffPath,
                target.to_string(),
                1,
                &format!("Diff {which} header contains invalid or traversing path"),
            );
            if is_plus {
                self.orphan = self.context_tail();
                self.current = None;
            }
            return;
        };
        match self.current {
            None => self.start_file(DiffFile::new(path, None, false)),
            Some(i) => {
                let file = &mut self.files[i];
                if !is_plus && (file.deleted || file.renamed) {
                    file.previous_path = Some(path.clone());
                    if file.deleted {
                        file.path = path;
                    }
                } else {
                    file.path = path;
                }
            }
        }
    }

    fn out_of_hunk(&mut self, raw: &'a str) {
        if raw.starts_with("diff --git ") {
            self.diff_git_line(raw);
            return;
        }
        if raw.starts_with("deleted file mode ") {
            if let Some(i) = self.current {
                self.files[i].deleted = true;
            }
            return;
        }
        if raw.starts_with("new file mode ") {
            if let Some(i) = self.current {
                self.files[i].added = true;
                if trim(raw).ends_with("120000") {
                    self.files[i].symlink = true;
                }
            }
            return;
        }
        if raw.starts_with("new mode ") {
            if let Some(i) = self.current
                && trim(raw).ends_with("120000")
            {
                self.files[i].symlink = true;
                self.files[i].mode_changed_to_symlink = true;
            }
            return;
        }
        if raw.starts_with("index ") {
            if let Some(i) = self.current
                && trim(raw).ends_with(" 120000")
            {
                self.files[i].symlink = true;
            }
            return;
        }
        if raw.starts_with("rename from ") {
            self.rename_line(raw, true);
            return;
        }
        if raw.starts_with("rename to ") {
            self.rename_line(raw, false);
            return;
        }
        if raw.starts_with("--- ") || raw.starts_with("+++ ") {
            self.marker_line(raw);
            return;
        }
        if raw.starts_with("@@@ ") {
            let file = self.current_path();
            self.fail(
                RuleId::InvalidDiffFormat,
                file,
                1,
                "Combined diff format (@@@) is not permitted by tamper gate",
            );
            return;
        }
        if let Some(caps) = HUNK_HEADER_RE.captures(raw) {
            self.old_remaining = caps.get(raw, 2).map_or(1.0, number);
            self.current_new_line = caps.get(raw, 3).map_or(0.0, number);
            self.new_remaining = caps.get(raw, 4).map_or(1.0, number);
            self.saw_hunk = true;
            self.ctx_len = 0;
            self.orphan.clear();
            let line = as_line(self.current_new_line);
            if let Some(i) = self.current {
                self.files[i].hunk_events.push(HunkEvent {
                    kind: HunkKind::HunkStart,
                    line,
                    content: raw,
                });
            }
            return;
        }
        if self.saw_hunk && raw.starts_with('+') && !raw.starts_with("+++ ") {
            self.fail_in_current("Added line outside declared hunk line count");
            let text: &'a str = &raw[1..];
            let line = nonzero_line(self.current_new_line);
            if let Some(i) = self.current {
                let file = &mut self.files[i];
                let ctx_len = self.ctx_len.min(file.context_pool.len());
                let ctx_start = file.context_pool.len() - ctx_len;
                file.added_lines.push(AddedLine {
                    line,
                    content: text,
                    ctx_start,
                    ctx_len,
                });
                file.hunk_events.push(HunkEvent {
                    kind: HunkKind::Added,
                    line,
                    content: text,
                });
            }
            self.current_new_line += 1.0;
        }
    }
}

pub fn parse_unified_diff(unified_diff: &str) -> ParsedDiff<'_> {
    let mut state = State {
        files: Vec::new(),
        issues: Vec::new(),
        current: None,
        current_new_line: 0.0,
        old_remaining: 0.0,
        new_remaining: 0.0,
        saw_hunk: false,
        ctx_len: 0,
        orphan: Vec::new(),
    };
    let mut lines_seen = 0usize;
    let mut lines = split_lines(unified_diff).peekable();
    while let Some(raw) = lines.next() {
        lines_seen += 1;
        let trailing_empty = raw.is_empty() && lines.peek().is_none();
        if jsre::budget_exhausted() || (lines_seen > MAX_DIFF_LINES && !trailing_empty) {
            jsre::trip();
            break;
        }
        if (state.old_remaining > 0.0 || state.new_remaining > 0.0) && state.in_hunk(raw) {
            continue;
        }
        state.out_of_hunk(raw);
    }
    if !trim(unified_diff).is_empty() && state.files.is_empty() && state.issues.is_empty() {
        state.fail(
            RuleId::InvalidDiffFormat,
            "<diff>".to_string(),
            1,
            "Non-empty unifiedDiff contains no valid diff headers",
        );
    }
    ParsedDiff {
        files: state.files,
        issues: state.issues,
    }
}

impl<'a> DiffFile<'a> {
    pub fn context(&self, added: &AddedLine<'a>) -> &[&'a str] {
        &self.context_pool[added.ctx_start..added.ctx_start + added.ctx_len]
    }
}
