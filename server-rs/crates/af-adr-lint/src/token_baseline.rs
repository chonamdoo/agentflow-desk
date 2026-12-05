use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::Violation;
use crate::design_values::{Pattern, PatternCounts, RULE_ID, count_gpui_direct_design_values};
use crate::diff::run_git;
use crate::lexer::{Language, lex_source};

pub const BASELINE_PATH: &str = "experiments/desk-gpui/design-token-baseline.json";
const SCAN_ROOT: &str = "experiments/desk-gpui/crates/desk-gpui/src";
const FILES_KEY: &str = "files";

pub type TokenCounts = BTreeMap<String, PatternCounts>;

pub fn count_tree(repo_root: &Path) -> Result<TokenCounts, String> {
    let mut rel_paths = Vec::new();
    collect_rs_files(&repo_root.join(SCAN_ROOT), SCAN_ROOT, &mut rel_paths)?;
    let mut counts = TokenCounts::new();
    for rel_path in rel_paths {
        let source = fs::read_to_string(repo_root.join(&rel_path))
            .map_err(|err| format!("failed to read {rel_path}: {err}"))?;
        let lexed = lex_source(Language::Rust, &source);
        if let Some(file_counts) = count_gpui_direct_design_values(&rel_path, &lexed)
            && file_counts.iter().any(|count| *count > 0)
        {
            counts.insert(rel_path, file_counts);
        }
    }
    Ok(counts)
}

fn collect_rs_files(dir: &Path, rel_dir: &str, out: &mut Vec<String>) -> Result<(), String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("failed to read {rel_dir}: {err}")),
    };
    let mut children = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("failed to read {rel_dir}: {err}"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| format!("non-UTF-8 path under {rel_dir}: {name:?}"))?;
        let file_type = entry
            .file_type()
            .map_err(|err| format!("failed to stat {rel_dir}/{name}: {err}"))?;
        children.push((name, file_type));
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, file_type) in children {
        let rel_path = format!("{rel_dir}/{name}");
        if file_type.is_dir() {
            collect_rs_files(&dir.join(&name), &rel_path, out)?;
        } else if file_type.is_file() && name.ends_with(".rs") {
            out.push(rel_path);
        }
    }
    Ok(())
}

pub fn render_baseline(counts: &TokenCounts) -> String {
    let mut out = format!("{{\n  \"{FILES_KEY}\": {{");
    for (index, (path, file_counts)) in counts.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("\n    ");
        push_json_string(&mut out, path);
        out.push_str(": { ");
        for (slot, pattern) in Pattern::ALL.iter().enumerate() {
            if slot > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!(
                "\"{}\": {}",
                pattern.label(),
                file_counts[*pattern as usize]
            ));
        }
        out.push_str(" }");
    }
    if !counts.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("}\n}\n");
    out
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
}

pub fn parse_baseline(text: &str) -> Result<TokenCounts, String> {
    let mut parser = JsonParser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    let root = parser.parse_value()?;
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(format!("unexpected trailing data at byte {}", parser.pos));
    }
    let root = expect_object(root, "top level")?;
    let mut files = None;
    for (key, value) in root {
        if key != FILES_KEY {
            return Err(format!("unknown top-level key {key:?}"));
        }
        files = Some(expect_object(value, FILES_KEY)?);
    }
    let files = files.ok_or_else(|| format!("missing top-level key {FILES_KEY:?}"))?;
    let mut counts = TokenCounts::new();
    for (path, value) in files {
        let mut file_counts = [0; 4];
        for (label, count) in expect_object(value, &path)? {
            let Some(pattern) = Pattern::ALL.iter().find(|p| p.label() == label) else {
                return Err(format!("unknown pattern {label:?} for {path}"));
            };
            let Json::Number(count) = count else {
                return Err(format!("{label} for {path} must be a non-negative integer"));
            };
            file_counts[*pattern as usize] = count;
        }
        counts.insert(path, file_counts);
    }
    Ok(counts)
}

enum Json {
    Object(Vec<(String, Json)>),
    String,
    Number(usize),
}

fn expect_object(value: Json, what: &str) -> Result<Vec<(String, Json)>, String> {
    match value {
        Json::Object(members) => Ok(members),
        _ => Err(format!("{what} must be a JSON object")),
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl JsonParser<'_> {
    fn skip_whitespace(&mut self) {
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|b| matches!(b, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        self.skip_whitespace();
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!(
                "expected `{}` at byte {}",
                expected as char, self.pos
            ))
        }
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_whitespace();
        match self.bytes.get(self.pos) {
            Some(b'{') => self.parse_object(),
            Some(b'"') => self.parse_string().map(|_| Json::String),
            Some(b) if b.is_ascii_digit() => self.parse_number(),
            _ => Err(format!("unsupported JSON value at byte {}", self.pos)),
        }
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.expect_byte(b'{')?;
        let mut members: Vec<(String, Json)> = Vec::new();
        self.skip_whitespace();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Object(members));
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            if members.iter().any(|(existing, _)| *existing == key) {
                return Err(format!("duplicate key {key:?}"));
            }
            self.expect_byte(b':')?;
            let value = self.parse_value()?;
            members.push((key, value));
            self.skip_whitespace();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(members));
                }
                _ => return Err(format!("expected `,` or `}}` at byte {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(format!("expected a string at byte {}", self.pos));
        }
        self.pos += 1;
        let mut raw = Vec::new();
        loop {
            match self.bytes.get(self.pos) {
                Some(b'"') => {
                    self.pos += 1;
                    break;
                }
                Some(b'\\') => match self.bytes.get(self.pos + 1) {
                    Some(&escaped @ (b'"' | b'\\' | b'/')) => {
                        raw.push(escaped);
                        self.pos += 2;
                    }
                    _ => return Err(format!("unsupported escape at byte {}", self.pos)),
                },
                Some(b) if *b < 0x20 => {
                    return Err(format!("control character in string at byte {}", self.pos));
                }
                Some(b) => {
                    raw.push(*b);
                    self.pos += 1;
                }
                None => return Err("unterminated string".to_string()),
            }
        }
        String::from_utf8(raw).map_err(|_| "string is not valid UTF-8".to_string())
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        if self
            .bytes
            .get(self.pos)
            .is_some_and(|b| matches!(b, b'.' | b'e' | b'E'))
        {
            return Err(format!("number at byte {start} must be an integer"));
        }
        let digits = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| format!("invalid number at byte {start}"))?;
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(format!("number at byte {start} has a leading zero"));
        }
        digits
            .parse::<usize>()
            .map(Json::Number)
            .map_err(|_| format!("number at byte {start} is out of range"))
    }
}

pub fn check_design_tokens(
    repo_root: &Path,
    ratchet_base: Option<&str>,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let current = count_tree(repo_root)?;
    let baseline = match fs::read_to_string(repo_root.join(BASELINE_PATH)) {
        Ok(text) => parse_baseline(&text).map_err(|err| format!("{BASELINE_PATH}: {err}"))?,
        Err(err) if err.kind() == ErrorKind::NotFound => TokenCounts::new(),
        Err(err) => return Err(format!("failed to read {BASELINE_PATH}: {err}")),
    };

    for (path, file_counts) in &current {
        let allowed = baseline.get(path).copied().unwrap_or([0; 4]);
        for pattern in Pattern::ALL {
            let count = file_counts[pattern as usize];
            let limit = allowed[pattern as usize];
            if count > limit {
                violations.push(Violation {
                    path: path.clone(),
                    line: 1,
                    rule: RULE_ID,
                    message: format!(
                        "{} count {count} exceeds {limit} in {BASELINE_PATH}; replace the new direct value with a theme.rs or design_tokens.rs token",
                        pattern.label()
                    ),
                });
            }
        }
    }

    let Some(base_ref) = ratchet_base else {
        return Ok(());
    };
    let Some(base_text) = load_at_ref(repo_root, base_ref, BASELINE_PATH)? else {
        return Ok(());
    };
    let base_baseline = parse_baseline(&base_text)
        .map_err(|err| format!("{BASELINE_PATH} at {base_ref}: {err}"))?;
    for (path, file_counts) in &baseline {
        let before = base_baseline.get(path).copied().unwrap_or([0; 4]);
        for pattern in Pattern::ALL {
            let after = file_counts[pattern as usize];
            let previous = before[pattern as usize];
            if after > previous {
                violations.push(Violation {
                    path: BASELINE_PATH.to_string(),
                    line: 1,
                    rule: RULE_ID,
                    message: format!(
                        "{} baseline for {path} rises from {previous} to {after} against {base_ref}; the baseline may only go down",
                        pattern.label()
                    ),
                });
            }
        }
    }
    Ok(())
}

fn load_at_ref(repo_root: &Path, git_ref: &str, rel_path: &str) -> Result<Option<String>, String> {
    let commit = format!("{git_ref}^{{commit}}");
    run_git(repo_root, &["rev-parse", "--verify", "--quiet", &commit])?;
    let object = format!("{git_ref}:{rel_path}");
    if run_git(repo_root, &["cat-file", "-e", &object]).is_err() {
        return Ok(None);
    }
    run_git(repo_root, &["-c", "core.quotepath=false", "show", &object]).map(Some)
}
