use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::Violation;
use crate::design_values::{Pattern, PatternCounts, RULE_ID, count_gpui_direct_design_values};
use crate::diff::DiffSource;
use crate::lexer::{Language, lex_source};

pub const BASELINE_PATH: &str = "experiments/desk-gpui/design-token-baseline.json";
const SCAN_ROOTS: [&str; 5] = [
    "experiments/desk-gpui/crates/desk-gpui/src",
    "experiments/desk-gpui/crates/desk-ui-kit/src",
    "experiments/desk-gpui/crates/desk-pane-chat/src",
    "experiments/desk-gpui/crates/desk-pane-bots/src",
    "experiments/desk-gpui/crates/desk-pane-ops/src",
];
const FILES_KEY: &str = "files";

pub type TokenCounts = BTreeMap<String, PatternCounts>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Snapshot {
    WorkingTree,
    Index,
}

pub fn count_tree(repo_root: &Path, snapshot: Snapshot) -> Result<TokenCounts, String> {
    let mut args = vec!["-c", "core.quotepath=false", "ls-files", "-z", "--"];
    args.extend(SCAN_ROOTS);
    let listing = run_git(repo_root, &args)?;
    let rel_paths: Vec<&str> = listing
        .split('\0')
        .filter(|path| path.ends_with(".rs"))
        .collect();
    if rel_paths.is_empty() {
        return Err(format!(
            "no tracked .rs files under {}",
            SCAN_ROOTS.join(", ")
        ));
    }
    let mut counts = TokenCounts::new();
    for rel_path in rel_paths {
        let Some(source) = read_snapshot_file(repo_root, snapshot, rel_path)? else {
            continue;
        };
        let lexed = lex_source(Language::Rust, &source);
        if let Some(file_counts) = count_gpui_direct_design_values(rel_path, &lexed) {
            counts.insert(rel_path.to_string(), file_counts);
        }
    }
    Ok(counts)
}

fn read_snapshot_file(
    repo_root: &Path,
    snapshot: Snapshot,
    rel_path: &str,
) -> Result<Option<String>, String> {
    match snapshot {
        Snapshot::WorkingTree => match fs::read_to_string(repo_root.join(rel_path)) {
            Ok(text) => Ok(Some(text)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("failed to read {rel_path}: {err}")),
        },
        Snapshot::Index => load_at_ref(repo_root, "", rel_path),
    }
}

pub fn nonzero_counts(counts: &TokenCounts) -> TokenCounts {
    counts
        .iter()
        .filter(|(_, file_counts)| file_counts.iter().any(|count| *count > 0))
        .map(|(path, file_counts)| (path.clone(), *file_counts))
        .collect()
}

fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(args)
        .output()
        .map_err(|err| format!("failed to execute git: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed (exit {:?}): {}",
            args.join(" "),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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
    source: Option<&DiffSource>,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let (base_ref, snapshot) = match source {
        Some(DiffSource::Staged) => ("HEAD".to_string(), Snapshot::Index),
        Some(DiffSource::Base(git_ref)) => {
            let merge_base = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "merge-base",
                    git_ref.as_str(),
                    "HEAD",
                ],
            )?;
            (merge_base.trim().to_string(), Snapshot::WorkingTree)
        }
        _ => return Err("--check-design-tokens requires --base <ref> or --staged".to_string()),
    };

    let current = count_tree(repo_root, snapshot)?;
    let baseline = match read_snapshot_file(repo_root, snapshot, BASELINE_PATH)? {
        Some(text) => parse_baseline(&text).map_err(|err| format!("{BASELINE_PATH}: {err}"))?,
        None => TokenCounts::new(),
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

    for (path, entry) in &baseline {
        let Some(file_counts) = current.get(path) else {
            violations.push(baseline_violation(format!(
                "entry {path} names no tracked source file checked by {RULE_ID}; remove it, or move it to the path git reports as its rename"
            )));
            continue;
        };
        for pattern in Pattern::ALL {
            let recorded = entry[pattern as usize];
            let count = file_counts[pattern as usize];
            if recorded > count {
                violations.push(baseline_violation(format!(
                    "{} baseline for {path} is {recorded} but the file has {count}; lower it to {count}",
                    pattern.label()
                )));
            }
        }
    }

    let Some(base_text) = load_at_ref(repo_root, &base_ref, BASELINE_PATH)? else {
        return Ok(());
    };
    let base_baseline = parse_baseline(&base_text)
        .map_err(|err| format!("{BASELINE_PATH} at {base_ref}: {err}"))?;
    let renames = renamed_sources(repo_root, &base_ref, snapshot)?;
    for (path, entry) in &baseline {
        let before = base_baseline
            .get(path)
            .or_else(|| renames.get(path).and_then(|old| base_baseline.get(old)))
            .copied()
            .unwrap_or([0; 4]);
        for pattern in Pattern::ALL {
            let after = entry[pattern as usize];
            let previous = before[pattern as usize];
            if after > previous {
                violations.push(baseline_violation(format!(
                    "{} baseline for {path} rises from {previous} to {after} against {base_ref}; the baseline may only go down",
                    pattern.label()
                )));
            }
        }
    }
    Ok(())
}

fn baseline_violation(message: String) -> Violation {
    Violation {
        path: BASELINE_PATH.to_string(),
        line: 1,
        rule: RULE_ID,
        message,
    }
}

fn renamed_sources(
    repo_root: &Path,
    base_ref: &str,
    snapshot: Snapshot,
) -> Result<BTreeMap<String, String>, String> {
    let mut args = vec![
        "-c",
        "core.quotepath=false",
        "diff",
        "-M",
        "--name-status",
        "-z",
    ];
    if snapshot == Snapshot::Index {
        args.push("--cached");
    }
    args.extend([base_ref, "--"]);
    args.extend(SCAN_ROOTS);
    let output = run_git(repo_root, &args)?;
    let mut fields = output.split('\0').filter(|field| !field.is_empty());
    let mut renames = BTreeMap::new();
    while let Some(status) = fields.next() {
        let paired = status.starts_with('R') || status.starts_with('C');
        let Some(first) = fields.next() else {
            break;
        };
        if !paired {
            continue;
        }
        let Some(second) = fields.next() else {
            break;
        };
        if status.starts_with('R') {
            renames.insert(second.to_string(), first.to_string());
        }
    }
    Ok(renames)
}

fn load_at_ref(repo_root: &Path, git_ref: &str, rel_path: &str) -> Result<Option<String>, String> {
    if !git_ref.is_empty() {
        let commit = format!("{git_ref}^{{commit}}");
        run_git(repo_root, &["rev-parse", "--verify", "--quiet", &commit])?;
    }
    let object = format!("{git_ref}:{rel_path}");
    if run_git(repo_root, &["cat-file", "-e", &object]).is_err() {
        return Ok(None);
    }
    run_git(repo_root, &["-c", "core.quotepath=false", "show", &object]).map(Some)
}
