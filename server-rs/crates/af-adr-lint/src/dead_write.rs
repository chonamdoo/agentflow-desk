use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde_json::{Value, json};
use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, ExprField, ExprLit, ExprMethodCall, ExprPath, ImplItem, Item, Lit, Macro,
    Member, Visibility,
};

use crate::Violation;
use crate::diff::{DiffSource, FileDiff, FileStatus, HunkLine, validate_git_ref_arg};
use crate::lexer::{Language, lex_code_scan};
use crate::w7b1_ratchets::is_desk_db_src_path;

pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-adr-lint/src/dead_write.rs, its CLI flags in af-adr-lint, tools/dead-write-baseline.json, and its check-adr-ci.sh hook once settings keys are generated from a single schema so unread keys fail at compile time (ADR-0035 §6.6).";
pub const DEAD_WRITE_RULE: &str = "ADR-0035-DEAD-WRITE";
pub const DEAD_WRITE_BASELINE_PATH: &str = "tools/dead-write-baseline.json";
pub const DEAD_WRITE_SCHEMA_VERSION: u64 = 1;

const REQUIRED_SCAN_ROOTS: [&str; 3] = [
    "server-rs/crates/af-desk-db/src",
    "server-rs/crates/af-desk-db/migrations",
    "server-rs/crates/af-desk-server/src",
];

const WALK_SKIP_DIRS: [&str; 7] = [
    "target",
    ".git",
    "node_modules",
    "dist",
    "build",
    ".next",
    ".turbo",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadWriteMode {
    Count,
    Ratchet,
}

impl DeadWriteMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "count" => Ok(Self::Count),
            "ratchet" => Ok(Self::Ratchet),
            other => Err(format!(
                "invalid --dead-write-mode '{other}' (expected count or ratchet)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Ratchet => "ratchet",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadWriteFormat {
    Text,
    Json,
}

impl DeadWriteFormat {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            other => Err(format!(
                "invalid --dead-write-format '{other}' (expected text or json)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeadWriteCategory {
    SettingKey,
    DbColumn,
    TestOnlyPubFn,
}

impl DeadWriteCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SettingKey => "setting_key",
            Self::DbColumn => "db_column",
            Self::TestOnlyPubFn => "test_only_pub_fn",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeadWriteFinding {
    pub key: String,
    pub category: DeadWriteCategory,
    pub path: String,
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadWriteReport {
    pub mode: DeadWriteMode,
    pub commit_sha: Option<String>,
    pub tree_sha: Option<String>,
    pub baseline_path: String,
    pub baseline_loaded: bool,
    pub findings: Vec<DeadWriteFinding>,
    pub new_findings: Vec<DeadWriteFinding>,
    pub removed_baseline_items: Vec<String>,
    pub violations: Vec<Violation>,
}

impl DeadWriteReport {
    pub fn render_json(&self) -> String {
        let setting_count = self
            .findings
            .iter()
            .filter(|f| f.category == DeadWriteCategory::SettingKey)
            .count();
        let db_col_count = self
            .findings
            .iter()
            .filter(|f| f.category == DeadWriteCategory::DbColumn)
            .count();
        let pub_fn_count = self
            .findings
            .iter()
            .filter(|f| f.category == DeadWriteCategory::TestOnlyPubFn)
            .count();

        let findings_json: Vec<Value> = self
            .findings
            .iter()
            .map(|f| {
                json!({
                    "key": f.key,
                    "category": f.category.as_str(),
                    "path": f.path,
                    "line": f.line,
                    "reason": f.reason,
                })
            })
            .collect();
        let new_json: Vec<Value> = self
            .new_findings
            .iter()
            .map(|f| {
                json!({
                    "key": f.key,
                    "category": f.category.as_str(),
                    "path": f.path,
                    "line": f.line,
                    "reason": f.reason,
                })
            })
            .collect();
        let violations_json: Vec<Value> = self
            .violations
            .iter()
            .map(|v| {
                json!({
                    "rule": v.rule,
                    "path": v.path,
                    "line": v.line,
                    "message": v.message,
                })
            })
            .collect();

        let payload = json!({
            "schemaVersion": DEAD_WRITE_SCHEMA_VERSION,
            "mode": self.mode.as_str(),
            "commitSha": self.commit_sha,
            "treeSha": self.tree_sha,
            "baselinePath": self.baseline_path,
            "baselineLoaded": self.baseline_loaded,
            "counts": {
                "total": self.findings.len(),
                "settingKey": setting_count,
                "dbColumn": db_col_count,
                "testOnlyPubFn": pub_fn_count,
                "newFindings": self.new_findings.len(),
                "removedBaselineItems": self.removed_baseline_items.len(),
            },
            "findings": findings_json,
            "newFindings": new_json,
            "removedBaselineItems": self.removed_baseline_items,
            "violations": violations_json,
        });
        serde_json::to_string_pretty(&payload).unwrap_or_default()
    }

    pub fn render_text(&self) -> String {
        let setting_count = self
            .findings
            .iter()
            .filter(|f| f.category == DeadWriteCategory::SettingKey)
            .count();
        let db_col_count = self
            .findings
            .iter()
            .filter(|f| f.category == DeadWriteCategory::DbColumn)
            .count();
        let pub_fn_count = self
            .findings
            .iter()
            .filter(|f| f.category == DeadWriteCategory::TestOnlyPubFn)
            .count();

        let mut out = format!(
            "af-adr-lint dead-write [mode={}]: total={} (setting_key={}, db_column={}, test_only_pub_fn={}) new={} removable_baseline={} violations={}\n",
            self.mode.as_str(),
            self.findings.len(),
            setting_count,
            db_col_count,
            pub_fn_count,
            self.new_findings.len(),
            self.removed_baseline_items.len(),
            self.violations.len(),
        );
        for v in &self.violations {
            out.push_str(&format!("{v}\n"));
        }
        out
    }
}

pub fn render_dead_write_baseline(findings: &[DeadWriteFinding]) -> String {
    let items: Vec<&str> = findings
        .iter()
        .map(|f| f.key.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let payload = json!({
        "schemaVersion": DEAD_WRITE_SCHEMA_VERSION,
        "items": items,
    });
    let mut rendered = serde_json::to_string_pretty(&payload).unwrap_or_default();
    rendered.push('\n');
    rendered
}

pub fn parse_dead_write_baseline(raw: &str) -> Result<BTreeSet<String>, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|err| format!("invalid dead-write baseline JSON: {err}"))?;
    let Some(obj) = val.as_object() else {
        return Err("dead-write baseline must be a JSON object".to_string());
    };
    for key in obj.keys() {
        if key != "schemaVersion" && key != "items" {
            return Err(format!("unknown key '{key}' in dead-write baseline"));
        }
    }
    let version = obj
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| "missing or invalid schemaVersion in dead-write baseline".to_string())?;
    if version != DEAD_WRITE_SCHEMA_VERSION {
        return Err(format!(
            "unsupported dead-write baseline schemaVersion {version} (expected {DEAD_WRITE_SCHEMA_VERSION})"
        ));
    }
    let arr = obj
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid items array in dead-write baseline".to_string())?;
    let mut set = BTreeSet::new();
    for entry in arr {
        let Some(key) = entry.as_str() else {
            return Err("dead-write baseline items must be strings".to_string());
        };
        if !(key.starts_with("setting_key:")
            || key.starts_with("db_column:")
            || key.starts_with("test_only_pub_fn:"))
        {
            return Err(format!(
                "invalid dead-write baseline key '{key}' (missing category prefix)"
            ));
        }
        if !set.insert(key.to_string()) {
            return Err(format!("duplicate dead-write baseline key '{key}'"));
        }
    }
    Ok(set)
}

fn baseline_git_path(repo_root: &Path, baseline_rel: &str) -> Result<String, String> {
    let root = std::path::absolute(repo_root).map_err(|err| err.to_string())?;
    let full = root.join(baseline_rel);
    let relative = full
        .strip_prefix(&root)
        .map_err(|_| format!("baseline must be inside {}: {baseline_rel}", root.display()))?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if parts.pop().is_some() => {}
            std::path::Component::Normal(name) => parts.push(name.to_string_lossy()),
            _ => return Err(format!("baseline must be repo-relative: {baseline_rel}")),
        }
    }
    Ok(parts.join("/"))
}

pub fn check_dead_writes(
    repo_root: &Path,
    mode: DeadWriteMode,
    baseline_rel: &str,
    base_ref: Option<&str>,
) -> Result<DeadWriteReport, String> {
    if let Some(base) = base_ref {
        validate_git_ref_arg(base, "--dead-write-base")?;
    }
    let normalized = baseline_git_path(repo_root, baseline_rel)?;
    let baseline_rel = normalized.as_str();
    let findings = scan_dead_writes(repo_root)?;

    let (commit_sha, tree_sha) = if repo_root.join(".git").exists() {
        let head = run_git(repo_root, &["rev-parse", "HEAD"])?;
        let tree = run_git(repo_root, &["rev-parse", "HEAD^{tree}"])?;
        (Some(head), Some(tree))
    } else {
        (None, None)
    };

    let mut violations = Vec::new();
    let baseline_full = repo_root.join(baseline_rel);
    let (baseline_opt, baseline_loaded) = match fs::read_to_string(&baseline_full) {
        Ok(raw) => match parse_dead_write_baseline(&raw) {
            Ok(parsed) => (Some(parsed), true),
            Err(err) => {
                violations.push(Violation {
                    path: baseline_rel.to_string(),
                    line: 1,
                    rule: DEAD_WRITE_RULE,
                    message: format!("{baseline_rel}: {err}"),
                });
                (None, false)
            }
        },
        Err(err) => {
            violations.push(Violation {
                path: baseline_rel.to_string(),
                line: 1,
                rule: DEAD_WRITE_RULE,
                message: format!("failed to read dead-write baseline {baseline_rel}: {err}"),
            });
            (None, false)
        }
    };

    let mut new_findings = Vec::new();
    let mut removed_baseline_items = Vec::new();

    if let Some(baseline) = &baseline_opt {
        let current_keys: BTreeSet<&str> = findings.iter().map(|f| f.key.as_str()).collect();
        for finding in &findings {
            if !baseline.contains(&finding.key) {
                new_findings.push(finding.clone());
                violations.push(Violation {
                    path: finding.path.clone(),
                    line: finding.line,
                    rule: DEAD_WRITE_RULE,
                    message: format!(
                        "new dead write '{}' ({}) not in {baseline_rel}; wire a production reader/caller or remove the dead write (do not grow the shrink-only baseline)",
                        finding.key, finding.reason
                    ),
                });
            }
        }
        for item in baseline {
            if !current_keys.contains(item.as_str()) {
                removed_baseline_items.push(item.clone());
            }
        }

        if let Some(git_ref) = base_ref
            && repo_root.join(".git").exists()
        {
            let merge_base = run_git(
                repo_root,
                &["-c", "core.quotepath=false", "merge-base", git_ref, "HEAD"],
            )?;
            if let Some(base_raw) = git_show_optional(repo_root, &merge_base, baseline_rel)? {
                let base_items = parse_dead_write_baseline(&base_raw)
                    .map_err(|err| format!("{baseline_rel} at {git_ref}: {err}"))?;
                for item in baseline.difference(&base_items) {
                    violations.push(baseline_growth(baseline_rel, item));
                }
            }
        }
    }

    violations.sort();
    violations.dedup();

    Ok(DeadWriteReport {
        mode,
        commit_sha,
        tree_sha,
        baseline_path: baseline_rel.to_string(),
        baseline_loaded,
        findings,
        new_findings,
        removed_baseline_items,
        violations,
    })
}

fn baseline_growth(path: &str, item: &str) -> Violation {
    Violation {
        rule: DEAD_WRITE_RULE,
        path: path.to_owned(),
        line: 1,
        message: format!("dead-write baseline entry '{item}' was added; {path} is shrink-only"),
    }
}

fn changed_baseline_strings(mut line: &str, items: &mut BTreeSet<String>) -> Result<(), String> {
    while let Some(start) = line.find('"') {
        let mut strings = serde_json::Deserializer::from_str(&line[start..]).into_iter::<String>();
        let value = strings.next().unwrap().map_err(|err| err.to_string())?;
        if value != "items" && value != "schemaVersion" {
            items.insert(value);
        }
        line = &line[start + strings.byte_offset()..];
    }
    Ok(())
}

fn check_baseline_patch(diff: &FileDiff, violations: &mut Vec<Violation>) -> Result<(), String> {
    let mut removed = BTreeSet::new();
    let mut added = BTreeSet::new();
    for line in diff.hunks.iter().flat_map(|hunk| &hunk.lines) {
        match line {
            HunkLine::Removed { text } => changed_baseline_strings(text, &mut removed)?,
            HunkLine::Added { text, .. } => changed_baseline_strings(text, &mut added)?,
            HunkLine::Context { .. } => {}
        }
    }
    violations.extend(
        added
            .difference(&removed)
            .map(|item| baseline_growth(DEAD_WRITE_BASELINE_PATH, item)),
    );
    Ok(())
}

pub(crate) fn check_dead_write_baseline_diff(
    file_diffs: &[FileDiff],
    violations: &mut Vec<Violation>,
) {
    for diff in file_diffs.iter().filter(|diff| {
        diff.target_path() == Some(DEAD_WRITE_BASELINE_PATH)
            || diff.old_path.as_deref() == Some(DEAD_WRITE_BASELINE_PATH)
    }) {
        let result = match diff.status {
            FileStatus::Deleted => Err("dead-write baseline may not be deleted".to_string()),
            FileStatus::Renamed => {
                Err("dead-write baseline may not be renamed or replaced by a rename".to_string())
            }
            _ if diff.is_binary => Err("dead-write baseline must be a text file".to_string()),
            FileStatus::Added => parse_dead_write_baseline(&diff.synthesize_content()).map(|_| ()),
            FileStatus::Modified => check_baseline_patch(diff, violations),
        };
        if let Err(message) = result {
            violations.push(Violation {
                rule: DEAD_WRITE_RULE,
                path: DEAD_WRITE_BASELINE_PATH.to_string(),
                line: 1,
                message,
            });
        }
    }
}

pub fn check_dead_write_baseline_shrink_only(
    repo_root: &Path,
    file_diffs: &[FileDiff],
    source: &DiffSource,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    check_dead_write_baseline_diff(file_diffs, violations);
    let touched = file_diffs.iter().any(|d| {
        d.target_path() == Some(DEAD_WRITE_BASELINE_PATH)
            && matches!(d.status, FileStatus::Added | FileStatus::Modified)
    });
    if !touched || !repo_root.join(".git").exists() {
        return Ok(());
    }
    let (base_ref, current_raw) = match source {
        crate::diff::DiffSource::Staged => {
            let staged = git_show_optional(repo_root, "", DEAD_WRITE_BASELINE_PATH)?;
            ("HEAD".to_string(), staged)
        }
        crate::diff::DiffSource::Base(git_ref) => {
            let merge_base = run_git(
                repo_root,
                &["-c", "core.quotepath=false", "merge-base", git_ref, "HEAD"],
            )?;
            let wt = Some(
                fs::read_to_string(repo_root.join(DEAD_WRITE_BASELINE_PATH))
                    .map_err(|err| format!("{DEAD_WRITE_BASELINE_PATH}: {err}"))?,
            );
            (merge_base, wt)
        }
        _ => return Ok(()),
    };
    let Some(cur_text) = current_raw else {
        return Ok(());
    };
    let current_items = match parse_dead_write_baseline(&cur_text) {
        Ok(items) => items,
        Err(err) => {
            violations.push(Violation {
                path: DEAD_WRITE_BASELINE_PATH.to_string(),
                line: 1,
                rule: DEAD_WRITE_RULE,
                message: format!("{DEAD_WRITE_BASELINE_PATH}: {err}"),
            });
            return Ok(());
        }
    };
    let Some(base_text) = git_show_optional(repo_root, &base_ref, DEAD_WRITE_BASELINE_PATH)? else {
        return Ok(());
    };
    let base_items = parse_dead_write_baseline(&base_text)
        .map_err(|err| format!("{DEAD_WRITE_BASELINE_PATH} at {base_ref}: {err}"))?;
    violations.extend(
        current_items
            .difference(&base_items)
            .map(|item| baseline_growth(DEAD_WRITE_BASELINE_PATH, item)),
    );
    Ok(())
}

pub fn scan_dead_writes(repo_root: &Path) -> Result<Vec<DeadWriteFinding>, String> {
    for req in REQUIRED_SCAN_ROOTS {
        if !repo_root.join(req).is_dir() {
            return Err(format!("required dead-write scan root is missing: {req}"));
        }
    }

    let mut rust_entries = Vec::new();
    for root_rel in [
        "server-rs/crates",
        "experiments/desk-gpui/crates",
        "design/model/src",
    ] {
        let root_dir = repo_root.join(root_rel);
        if !root_dir.is_dir() {
            continue;
        }
        for path in walk_files(&root_dir, &["rs"]) {
            let rel = to_rel_posix(&path, repo_root);
            rust_entries.push((rel, path));
        }
    }

    let summaries =
        crate::wiring_inventory::map_parallel_bounded(&rust_entries, &|(rel, path)| {
            summarize_rust_file(rel, path)
        })?;

    let mut findings = Vec::new();
    collect_test_only_pub_fns(&summaries, &mut findings);
    collect_dead_db_columns(repo_root, &summaries, &mut findings)?;
    collect_dead_setting_keys(repo_root, &summaries, &mut findings)?;

    findings.sort();
    findings.dedup_by(|a, b| a.key == b.key);
    Ok(findings)
}

struct SettingsRsSummary {
    candidates: BTreeMap<String, WrittenSettingCandidate>,
    mapped_struct_fields: BTreeMap<String, String>,
    settings_reader_literals: BTreeMap<String, BTreeSet<String>>,
    settings_fn_edges: BTreeMap<String, BTreeSet<String>>,
}

struct RustFileSummary {
    rel: String,
    decls: Vec<PubFnDecl>,
    prod_refs: BTreeSet<String>,
    test_refs: BTreeSet<String>,
    prod_sql_literals: Vec<(usize, String)>,
    settings_rs: Option<SettingsRsSummary>,
    gpui_settings_writes: BTreeMap<String, WrittenSettingCandidate>,
    external_strings: Option<BTreeSet<String>>,
    external_field_accesses: BTreeSet<String>,
}

fn summarize_rust_file(rel: &str, path: &Path) -> Result<RustFileSummary, String> {
    let src = fs::read_to_string(path).map_err(|err| format!("failed to read {rel}: {err}"))?;
    let ast =
        syn::parse_file(&src).map_err(|err| format!("failed to parse Rust file {rel}: {err}"))?;
    let is_test_file = is_rust_test_path(rel);
    let is_adr_lint = rel.starts_with("server-rs/crates/af-adr-lint/");
    let is_desk_db = is_desk_db_src_path(rel);
    let is_server_src = rel.starts_with("server-rs/crates/af-desk-server/src/");
    let is_target_crate = (is_server_src || is_desk_db) && !is_test_file;

    let mut part = AstPartitioner::new(rel, is_target_crate);
    part.visit_items(&ast.items, is_test_file);

    let needs_sql = !is_test_file && rel.starts_with("server-rs/crates/") && !is_adr_lint;
    let prod_sql_literals = if needs_sql {
        let local_consts = collect_local_str_consts(&ast.items);
        part.prod
            .string_literals
            .iter()
            .map(|(line, lit)| (*line, expand_local_str_consts(lit, &local_consts)))
            .collect()
    } else {
        Vec::new()
    };

    let mut settings_rs = None;
    let mut gpui_settings_writes = BTreeMap::new();
    let mut external_strings = None;
    let mut external_field_accesses = BTreeSet::new();

    if !is_test_file {
        if matches!(
            rel,
            "server-rs/crates/af-desk-db/src/settings.rs"
                | "server-rs/crates/af-desk-db-base/src/settings.rs"
        ) {
            let mut summary = SettingsRsSummary {
                candidates: BTreeMap::new(),
                mapped_struct_fields: BTreeMap::new(),
                settings_reader_literals: BTreeMap::new(),
                settings_fn_edges: BTreeMap::new(),
            };
            analyze_settings_rs(
                rel,
                &ast.items,
                &mut summary.candidates,
                &mut summary.mapped_struct_fields,
                &mut summary.settings_reader_literals,
                &mut summary.settings_fn_edges,
            );
            settings_rs = Some(summary);
        } else if rel == "experiments/desk-gpui/crates/desk-gpui/src/settings_pane.rs" {
            extract_gpui_settings_writes(rel, &ast.items, &mut gpui_settings_writes);
        } else if is_server_src || is_desk_db {
            external_strings = Some(
                part.prod
                    .string_literals
                    .into_iter()
                    .map(|(_, s)| s)
                    .collect(),
            );
            external_field_accesses = part.prod.field_accesses;
        }
    }

    let (prod_refs, test_refs) = if is_adr_lint {
        (BTreeSet::new(), BTreeSet::new())
    } else {
        (part.prod.refs, part.test.refs)
    };

    Ok(RustFileSummary {
        rel: rel.to_string(),
        decls: part.decls,
        prod_refs,
        test_refs,
        prod_sql_literals,
        settings_rs,
        gpui_settings_writes,
        external_strings,
        external_field_accesses,
    })
}

#[derive(Debug, Clone)]
struct PubFnDecl {
    rel: String,
    line: usize,
    name: String,
}

fn is_rust_test_path(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    format!("/{rel}").contains("/tests/")
        || name == "tests.rs"
        || name == "test_support.rs"
        || name.ends_with("_test.rs")
        || name.ends_with("_tests.rs")
}

fn has_cfg_test_attr(attrs: &[Attribute]) -> bool {
    for attr in attrs {
        if !attr.path().is_ident("cfg") {
            continue;
        }
        if let syn::Meta::List(list) = &attr.meta
            && tokens_enable_test(&list.tokens)
        {
            return true;
        }
    }
    false
}

fn tokens_enable_test(stream: &TokenStream) -> bool {
    let mut iter = stream.clone().into_iter().peekable();
    while let Some(tt) = iter.next() {
        match tt {
            TokenTree::Ident(ident) => {
                let name = ident.to_string();
                if name == "not" {
                    let _ = iter.next();
                } else if name == "test" {
                    return true;
                }
            }
            TokenTree::Group(group) if tokens_enable_test(&group.stream()) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn has_ffi_or_no_mangle(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("no_mangle")
            || attr.path().is_ident("export_name")
            || attr.path().is_ident("unsafe")
    })
}

struct RefCollector {
    refs: BTreeSet<String>,
    field_accesses: BTreeSet<String>,
    string_literals: Vec<(usize, String)>,
    enclosing_fn: Option<String>,
}

impl RefCollector {
    fn new() -> Self {
        Self {
            refs: BTreeSet::new(),
            field_accesses: BTreeSet::new(),
            string_literals: Vec::new(),
            enclosing_fn: None,
        }
    }

    fn record_ref(&mut self, ident: &str) {
        if self.enclosing_fn.as_deref() == Some(ident) {
            return;
        }
        self.refs.insert(ident.to_string());
    }

    fn scan_macro_tokens(&mut self, stream: TokenStream) {
        for tt in stream {
            match tt {
                TokenTree::Ident(ident) => {
                    let s = ident.to_string();
                    self.record_ref(&s);
                    self.field_accesses.insert(s);
                }
                TokenTree::Literal(lit) => {
                    if let Ok(syn::Lit::Str(lit_str)) =
                        syn::parse2::<syn::Lit>(TokenTree::Literal(lit.clone()).into())
                    {
                        self.string_literals
                            .push((lit.span().start().line, lit_str.value()));
                    }
                }
                TokenTree::Group(group) => {
                    self.scan_macro_tokens(group.stream());
                }
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for RefCollector {
    fn visit_item_use(&mut self, _i: &'ast syn::ItemUse) {}

    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        let prev = self.enclosing_fn.replace(i.sig.ident.to_string());
        visit::visit_block(self, &i.block);
        self.enclosing_fn = prev;
    }

    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        let prev = self.enclosing_fn.replace(i.sig.ident.to_string());
        visit::visit_block(self, &i.block);
        self.enclosing_fn = prev;
    }

    fn visit_expr_path(&mut self, i: &'ast ExprPath) {
        for seg in &i.path.segments {
            self.record_ref(&seg.ident.to_string());
        }
        visit::visit_expr_path(self, i);
    }

    fn visit_expr_method_call(&mut self, i: &'ast ExprMethodCall) {
        self.record_ref(&i.method.to_string());
        visit::visit_expr_method_call(self, i);
    }

    fn visit_expr_field(&mut self, i: &'ast ExprField) {
        if let Member::Named(ident) = &i.member {
            self.field_accesses.insert(ident.to_string());
        }
        visit::visit_expr_field(self, i);
    }

    fn visit_field_pat(&mut self, i: &'ast syn::FieldPat) {
        if let Member::Named(ident) = &i.member {
            self.field_accesses.insert(ident.to_string());
        }
        visit::visit_field_pat(self, i);
    }

    fn visit_expr_lit(&mut self, i: &'ast ExprLit) {
        if let Lit::Str(lit_str) = &i.lit {
            self.string_literals
                .push((lit_str.span().start().line, lit_str.value()));
        }
    }

    fn visit_macro(&mut self, i: &'ast Macro) {
        if i.path.is_ident("concat") {
            let mut joined = String::new();
            let mut line = 1usize;
            if collect_concat_literals(i.tokens.clone(), &mut joined, &mut line) {
                self.string_literals.push((line, joined));
            }
        }
        self.scan_macro_tokens(i.tokens.clone());
    }
}

fn collect_concat_literals(stream: TokenStream, out: &mut String, first_line: &mut usize) -> bool {
    let mut saw = false;
    for tt in stream {
        if let TokenTree::Literal(lit) = tt
            && let Ok(Lit::Str(s)) = syn::parse2::<Lit>(TokenTree::Literal(lit.clone()).into())
        {
            if !saw {
                *first_line = lit.span().start().line;
                saw = true;
            }
            out.push_str(&s.value());
        }
    }
    saw
}

struct AstPartitioner<'a> {
    rel: &'a str,
    collect_decls: bool,
    decls: Vec<PubFnDecl>,
    prod: RefCollector,
    test: RefCollector,
}

impl<'a> AstPartitioner<'a> {
    fn new(rel: &'a str, collect_decls: bool) -> Self {
        Self {
            rel,
            collect_decls,
            decls: Vec::new(),
            prod: RefCollector::new(),
            test: RefCollector::new(),
        }
    }

    fn visit_items(&mut self, items: &[Item], in_test: bool) {
        for item in items {
            let item_is_test = in_test || has_cfg_test_attr(item_attrs(item));
            match item {
                Item::Mod(item_mod) => {
                    if let Some((_, sub_items)) = &item_mod.content {
                        self.visit_items(sub_items, item_is_test);
                    }
                }
                Item::Fn(item_fn) => {
                    if !item_is_test
                        && self.collect_decls
                        && matches!(item_fn.vis, Visibility::Public(_))
                        && item_fn.sig.abi.is_none()
                        && !has_ffi_or_no_mangle(&item_fn.attrs)
                    {
                        let name = item_fn.sig.ident.to_string();
                        if name != "main" {
                            self.decls.push(PubFnDecl {
                                rel: self.rel.to_string(),
                                line: item_fn.sig.ident.span().start().line,
                                name,
                            });
                        }
                    }
                    if item_is_test {
                        self.test.visit_item_fn(item_fn);
                    } else {
                        self.prod.visit_item_fn(item_fn);
                    }
                }
                Item::Impl(item_impl) => {
                    let is_inherent = item_impl.trait_.is_none();
                    for impl_item in &item_impl.items {
                        let sub_test =
                            item_is_test || has_cfg_test_attr(impl_item_attrs(impl_item));
                        if let ImplItem::Fn(method) = impl_item {
                            if !sub_test
                                && self.collect_decls
                                && is_inherent
                                && matches!(method.vis, Visibility::Public(_))
                                && method.sig.abi.is_none()
                                && !has_ffi_or_no_mangle(&method.attrs)
                            {
                                let name = method.sig.ident.to_string();
                                if name != "main" {
                                    self.decls.push(PubFnDecl {
                                        rel: self.rel.to_string(),
                                        line: method.sig.ident.span().start().line,
                                        name,
                                    });
                                }
                            }
                            if sub_test {
                                self.test.visit_impl_item_fn(method);
                            } else {
                                self.prod.visit_impl_item_fn(method);
                            }
                        } else if sub_test {
                            self.test.visit_impl_item(impl_item);
                        } else {
                            self.prod.visit_impl_item(impl_item);
                        }
                    }
                }
                other => {
                    if item_is_test {
                        self.test.visit_item(other);
                    } else {
                        self.prod.visit_item(other);
                    }
                }
            }
        }
    }
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::ExternCrate(i) => &i.attrs,
        Item::Fn(i) => &i.attrs,
        Item::ForeignMod(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Macro(i) => &i.attrs,
        Item::Mod(i) => &i.attrs,
        Item::Static(i) => &i.attrs,
        Item::Struct(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        Item::TraitAlias(i) => &i.attrs,
        Item::Type(i) => &i.attrs,
        Item::Union(i) => &i.attrs,
        Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

fn impl_item_attrs(item: &ImplItem) -> &[Attribute] {
    match item {
        ImplItem::Const(i) => &i.attrs,
        ImplItem::Fn(i) => &i.attrs,
        ImplItem::Type(i) => &i.attrs,
        ImplItem::Macro(i) => &i.attrs,
        _ => &[],
    }
}

fn collect_test_only_pub_fns(files: &[RustFileSummary], findings: &mut Vec<DeadWriteFinding>) {
    let mut all_decls: Vec<&PubFnDecl> = Vec::new();
    let mut prod_refs: BTreeSet<&str> = BTreeSet::new();
    let mut test_refs: BTreeSet<&str> = BTreeSet::new();

    for file in files {
        all_decls.extend(file.decls.iter());
        prod_refs.extend(file.prod_refs.iter().map(String::as_str));
        test_refs.extend(file.test_refs.iter().map(String::as_str));
    }

    for decl in all_decls {
        if !prod_refs.contains(decl.name.as_str()) {
            let reason = if test_refs.contains(decl.name.as_str()) {
                "test_only_caller"
            } else {
                "zero_callers"
            };
            findings.push(DeadWriteFinding {
                key: format!("test_only_pub_fn:{}::{}", decl.rel, decl.name),
                category: DeadWriteCategory::TestOnlyPubFn,
                path: decl.rel.clone(),
                line: decl.line,
                reason: reason.to_string(),
            });
        }
    }
}

fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    let bytes = haystack.as_bytes();
    if bytes.len() < needle.len() {
        return false;
    }
    bytes
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn collect_dead_db_columns(
    repo_root: &Path,
    files: &[RustFileSummary],
    findings: &mut Vec<DeadWriteFinding>,
) -> Result<(), String> {
    let mut tables: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    for sql_path in walk_files(&migrations_dir, &["sql"]) {
        let rel = to_rel_posix(&sql_path, repo_root);
        let raw =
            fs::read_to_string(&sql_path).map_err(|err| format!("failed to read {rel}: {err}"))?;
        parse_sql_schema(&raw, &mut tables);
    }

    let mut prod_sql_literals: Vec<(&str, usize, &str)> = Vec::new();
    for file in files {
        if file.prod_sql_literals.is_empty() {
            continue;
        }
        let is_db_src = is_desk_db_src_path(&file.rel);
        for (line, expanded) in &file.prod_sql_literals {
            if is_db_src {
                parse_sql_schema(expanded, &mut tables);
            }
            prod_sql_literals.push((&file.rel, *line, expanded));
        }
    }

    tables.retain(|tbl, _| !tbl.starts_with("sqlite_") && tbl != "__drizzle_migrations");

    let mut scan = SqlColumnScan {
        tables: &tables,
        writes: BTreeMap::new(),
        reads: BTreeSet::new(),
        select_star_tables: BTreeSet::new(),
    };

    for (rel, line, raw_sql) in prod_sql_literals {
        if !(contains_ascii_ci(raw_sql, b"INSERT")
            || contains_ascii_ci(raw_sql, b"UPDATE")
            || contains_ascii_ci(raw_sql, b"SELECT")
            || contains_ascii_ci(raw_sql, b"DELETE"))
        {
            continue;
        }
        let clean = strip_sql_comments(raw_sql);
        let has_insert = contains_ascii_ci(&clean, b"INSERT");
        let has_update = contains_ascii_ci(&clean, b"UPDATE");
        let has_select = contains_ascii_ci(&clean, b"SELECT");
        let has_delete = contains_ascii_ci(&clean, b"DELETE");
        if !(has_insert || has_update || has_select || has_delete) {
            continue;
        }

        if has_insert || has_update || has_delete {
            let words = tokenize_sql_words(&clean);
            if has_insert {
                extract_insert_writes(&clean, &words, rel, line, &mut scan);
            }
            if has_update {
                extract_update_writes_and_reads(&clean, &words, rel, line, &mut scan);
            }
            if has_delete {
                extract_delete_reads(&clean, &words, &mut scan);
            }
        }
        if has_select {
            extract_select_reads(
                &clean,
                scan.tables,
                &mut scan.reads,
                &mut scan.select_star_tables,
            );
        }
    }

    for ((table, col), (rel, line)) in scan.writes {
        if scan.select_star_tables.contains(&table)
            || scan.reads.contains(&(table.clone(), col.clone()))
        {
            continue;
        }
        findings.push(DeadWriteFinding {
            key: format!("db_column:{table}.{col}"),
            category: DeadWriteCategory::DbColumn,
            path: rel,
            line,
            reason: "written_without_prod_sql_read".to_string(),
        });
    }
    Ok(())
}

struct SqlColumnScan<'a> {
    tables: &'a BTreeMap<String, BTreeSet<String>>,
    writes: BTreeMap<(String, String), (String, usize)>,
    reads: BTreeSet<(String, String)>,
    select_star_tables: BTreeSet<String>,
}

fn collect_local_str_consts(items: &[Item]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for item in items {
        if has_cfg_test_attr(item_attrs(item)) {
            continue;
        }
        match item {
            Item::Const(item_const) => {
                if let Some(val) = extract_str_expr(&item_const.expr) {
                    map.insert(item_const.ident.to_string(), val);
                }
            }
            Item::Mod(item_mod) => {
                if let Some((_, sub)) = &item_mod.content {
                    map.extend(collect_local_str_consts(sub));
                }
            }
            _ => {}
        }
    }
    map
}

fn extract_str_expr(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Some(s.value()),
        Expr::Macro(m) if m.mac.path.is_ident("concat") => {
            let mut out = String::new();
            let mut line = 1usize;
            collect_concat_literals(m.mac.tokens.clone(), &mut out, &mut line).then_some(out)
        }
        _ => None,
    }
}

fn expand_local_str_consts(raw: &str, consts: &BTreeMap<String, String>) -> String {
    if consts.is_empty() || !raw.contains('{') {
        return raw.to_string();
    }
    let mut out = raw.to_string();
    for (k, v) in consts {
        let needle = format!("{{{k}}}");
        if out.contains(&needle) {
            out = out.replace(&needle, v);
        }
    }
    out
}

fn strip_sql_comments(sql: &str) -> String {
    let mut chars = sql.chars().peekable();
    let mut out = String::with_capacity(sql.len());
    let mut quote = None;
    while let Some(ch) = chars.next() {
        if let Some(close) = quote {
            out.push(ch);
            if ch == close {
                if chars.next_if_eq(&close).is_some() {
                    out.push(close);
                } else {
                    quote = None;
                }
            }
        } else if ch == '-' && chars.next_if_eq(&'-').is_some() {
            while chars.next_if(|&c| c != '\n').is_some() {}
        } else if ch == '/' && chars.next_if_eq(&'*').is_some() {
            out.push(' ');
            while let Some(c) = chars.next() {
                if c == '*' && chars.next_if_eq(&'/').is_some() {
                    break;
                }
            }
        } else {
            quote = match ch {
                '\'' | '"' | '`' => Some(ch),
                '[' => Some(']'),
                _ => None,
            };
            out.push(ch);
        }
    }
    out
}

fn tokenize_sql_words(text: &str) -> Vec<(usize, usize, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((start, i, text[start..i].to_string()));
        } else {
            i += 1;
        }
    }
    out
}

fn strip_sql_ident_quotes(raw: &str) -> &str {
    raw.trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
}

fn find_matching_paren(text: &str, open_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_single = false;
    for (idx, &b) in bytes.iter().enumerate().skip(open_idx) {
        if b == b'\'' {
            in_single = !in_single;
            continue;
        }
        if in_single {
            continue;
        }
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn split_top_level_commas(body: &str) -> Vec<&str> {
    let bytes = body.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut in_single = false;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\'' {
            in_single = !in_single;
            continue;
        }
        if in_single {
            continue;
        }
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    parts
}

fn parse_sql_schema(raw: &str, tables: &mut BTreeMap<String, BTreeSet<String>>) {
    let clean = strip_sql_comments(raw);
    let words = tokenize_sql_words(&clean);
    let mut i = 0usize;
    while i < words.len() {
        let w = words[i].2.to_ascii_uppercase();
        if w == "CREATE"
            && words
                .get(i + 1)
                .is_some_and(|n| n.2.eq_ignore_ascii_case("TABLE"))
        {
            let mut idx = i + 2;
            if words
                .get(idx)
                .is_some_and(|n| n.2.eq_ignore_ascii_case("IF"))
                && words
                    .get(idx + 1)
                    .is_some_and(|n| n.2.eq_ignore_ascii_case("NOT"))
                && words
                    .get(idx + 2)
                    .is_some_and(|n| n.2.eq_ignore_ascii_case("EXISTS"))
            {
                idx += 3;
            }
            if let Some((_, tbl_end, tbl_name)) = words.get(idx) {
                let rest = &clean[*tbl_end..];
                if let Some(rel_open) = rest.find('(') {
                    let abs_open = *tbl_end + rel_open;
                    if let Some(abs_close) = find_matching_paren(&clean, abs_open) {
                        let body = &clean[abs_open + 1..abs_close];
                        let entry = tables.entry(tbl_name.clone()).or_default();
                        for part in split_top_level_commas(body) {
                            let trimmed = part.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let first = trimmed
                                .split_whitespace()
                                .next()
                                .map(strip_sql_ident_quotes)
                                .unwrap_or("");
                            let upper_first = first.to_ascii_uppercase();
                            if !first.is_empty()
                                && !matches!(
                                    upper_first.as_str(),
                                    "PRIMARY" | "FOREIGN" | "UNIQUE" | "CHECK" | "CONSTRAINT"
                                )
                                && first
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                            {
                                entry.insert(first.to_string());
                            }
                        }
                    }
                }
            }
        } else if w == "ALTER"
            && words
                .get(i + 1)
                .is_some_and(|n| n.2.eq_ignore_ascii_case("TABLE"))
            && let Some((_, _, tbl_name)) = words.get(i + 2)
            && words
                .get(i + 3)
                .is_some_and(|n| n.2.eq_ignore_ascii_case("ADD"))
        {
            let col_idx = if words
                .get(i + 4)
                .is_some_and(|n| n.2.eq_ignore_ascii_case("COLUMN"))
            {
                i + 5
            } else {
                i + 4
            };
            if let Some((_, _, col_name)) = words.get(col_idx)
                && !matches!(
                    col_name.to_ascii_uppercase().as_str(),
                    "CONSTRAINT" | "PRIMARY" | "FOREIGN" | "UNIQUE" | "CHECK"
                )
            {
                tables
                    .entry(tbl_name.clone())
                    .or_default()
                    .insert(col_name.clone());
            }
        }
        i += 1;
    }
}

fn mark_returning_reads(
    sql_tail: &str,
    table: &str,
    cols: &BTreeSet<String>,
    reads: &mut BTreeSet<(String, String)>,
    select_star_tables: &mut BTreeSet<String>,
) {
    let upper = sql_tail.to_ascii_uppercase();
    if let Some(pos) = upper.find("RETURNING") {
        let ret = &sql_tail[pos + "RETURNING".len()..];
        if ret.contains('*') {
            select_star_tables.insert(table.to_string());
        }
        for (_, _, tok) in tokenize_sql_words(ret) {
            if cols.contains(&tok) {
                reads.insert((table.to_string(), tok));
            }
        }
    }
}

fn extract_insert_writes(
    sql: &str,
    words: &[(usize, usize, String)],
    rel: &str,
    line: usize,
    scan: &mut SqlColumnScan<'_>,
) {
    let mut i = 0usize;
    while i < words.len() {
        if words[i].2.eq_ignore_ascii_case("INSERT") {
            let mut j = i + 1;
            while j < words.len() && j <= i + 4 && !words[j].2.eq_ignore_ascii_case("INTO") {
                j += 1;
            }
            if words
                .get(j)
                .is_some_and(|w| w.2.eq_ignore_ascii_case("INTO"))
                && let Some((_, tbl_end, tbl)) = words.get(j + 1)
                && let Some(cols) = scan.tables.get(tbl)
            {
                let rest = &sql[*tbl_end..];
                let trimmed_rest = rest.trim_start();
                if let Some(rel_open) = rest.find('(')
                    && trimmed_rest.starts_with('(')
                {
                    let abs_open = *tbl_end + rel_open;
                    if let Some(abs_close) = find_matching_paren(sql, abs_open) {
                        let col_list = &sql[abs_open + 1..abs_close];
                        for raw_col in col_list.split(',') {
                            let c = strip_sql_ident_quotes(raw_col);
                            if cols.contains(c) {
                                scan.writes
                                    .entry((tbl.clone(), c.to_string()))
                                    .or_insert_with(|| (rel.to_string(), line));
                            }
                        }
                        mark_returning_reads(
                            &sql[abs_close..],
                            tbl,
                            cols,
                            &mut scan.reads,
                            &mut scan.select_star_tables,
                        );
                    }
                }
            }
        }
        i += 1;
    }
}

fn extract_update_writes_and_reads(
    sql: &str,
    words: &[(usize, usize, String)],
    rel: &str,
    line: usize,
    scan: &mut SqlColumnScan<'_>,
) {
    let mut i = 0usize;
    while i < words.len() {
        if words[i].2.eq_ignore_ascii_case("UPDATE") {
            let mut j = i + 1;
            if words.get(j).is_some_and(|w| w.2.eq_ignore_ascii_case("OR")) {
                j += 2;
            }
            if let Some((_, _, tbl)) = words.get(j)
                && words
                    .get(j + 1)
                    .is_some_and(|w| w.2.eq_ignore_ascii_case("SET"))
                && let Some(cols) = scan.tables.get(tbl)
            {
                let set_start = words[j + 1].1;
                let mut clause_end = sql.len();
                let mut where_start = None;
                for w in &words[j + 2..] {
                    if w.2.eq_ignore_ascii_case("WHERE") {
                        clause_end = w.0;
                        where_start = Some(w.1);
                        break;
                    }
                    if w.2.eq_ignore_ascii_case("RETURNING") {
                        clause_end = w.0;
                        break;
                    }
                }
                let set_slice = &sql[set_start..clause_end];
                for assign in split_top_level_commas(set_slice) {
                    if let Some((lhs, rhs)) = assign.split_once('=') {
                        let col = strip_sql_ident_quotes(lhs);
                        if cols.contains(col) {
                            scan.writes
                                .entry((tbl.clone(), col.to_string()))
                                .or_insert_with(|| (rel.to_string(), line));
                        }
                        for (_, _, tok) in tokenize_sql_words(rhs) {
                            if cols.contains(&tok) {
                                scan.reads.insert((tbl.clone(), tok));
                            }
                        }
                    }
                }
                if let Some(ws) = where_start {
                    for (_, _, tok) in tokenize_sql_words(&sql[ws..]) {
                        if cols.contains(&tok) {
                            scan.reads.insert((tbl.clone(), tok));
                        }
                    }
                }
                mark_returning_reads(
                    &sql[set_start..],
                    tbl,
                    cols,
                    &mut scan.reads,
                    &mut scan.select_star_tables,
                );
            }
        }
        i += 1;
    }
}

fn extract_delete_reads(sql: &str, words: &[(usize, usize, String)], scan: &mut SqlColumnScan<'_>) {
    let mut i = 0usize;
    while i < words.len() {
        if words[i].2.eq_ignore_ascii_case("DELETE")
            && words
                .get(i + 1)
                .is_some_and(|w| w.2.eq_ignore_ascii_case("FROM"))
            && let Some((_, tbl_end, tbl)) = words.get(i + 2)
            && let Some(cols) = scan.tables.get(tbl)
        {
            let tail = &sql[*tbl_end..];
            for (_, _, tok) in tokenize_sql_words(tail) {
                if cols.contains(&tok) {
                    scan.reads.insert((tbl.clone(), tok));
                }
            }
            mark_returning_reads(
                tail,
                tbl,
                cols,
                &mut scan.reads,
                &mut scan.select_star_tables,
            );
        }
        i += 1;
    }
}

fn select_tokens(sql: &str) -> Vec<&str> {
    let mut chars = sql.char_indices().peekable();
    let mut tokens = Vec::new();
    while let Some((start, ch)) = chars.next() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(ch, '\'' | '"' | '`' | '[') {
            let close = if ch == '[' { ']' } else { ch };
            while let Some((_, inner)) = chars.next() {
                if inner == close && chars.next_if(|(_, next)| *next == close).is_none() {
                    break;
                }
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            while chars
                .next_if(|(_, c)| c.is_alphanumeric() || *c == '_')
                .is_some()
            {}
        }
        let end = chars.peek().map_or(sql.len(), |(end, _)| *end);
        tokens.push(&sql[start..end]);
    }
    tokens
}

fn select_body<'a>(tokens: &'a [&'a str]) -> &'a [&'a str] {
    let mut depth = 0;
    for (i, &token) in tokens.iter().enumerate() {
        match token {
            "(" => depth += 1,
            ")" if depth > 0 => depth -= 1,
            ")" | ";" => return &tokens[..i],
            _ if depth == 0
                && (["UNION", "EXCEPT", "INTERSECT", "RETURNING", "INSERT"]
                    .iter()
                    .any(|kw| token.eq_ignore_ascii_case(kw))
                    || (token.eq_ignore_ascii_case("ON")
                        && tokens
                            .get(i + 1)
                            .is_some_and(|t| t.eq_ignore_ascii_case("CONFLICT")))) =>
            {
                return &tokens[..i];
            }
            _ => {}
        }
    }
    tokens
}

fn select_tokens_with_depth<'a>(
    body: &'a [&'a str],
) -> impl Iterator<Item = (usize, &'a str, usize, usize)> {
    let mut paren_stack: Vec<bool> = Vec::new();
    let mut subquery_depth = 0usize;
    body.iter().enumerate().map(move |(pos, &word)| {
        match word {
            "(" => {
                let is_subquery = body.get(pos + 1).is_some_and(|next| {
                    next.eq_ignore_ascii_case("SELECT") || next.eq_ignore_ascii_case("WITH")
                });
                paren_stack.push(is_subquery);
                if is_subquery {
                    subquery_depth += 1;
                }
            }
            ")" => {
                if paren_stack.pop().unwrap_or(false) {
                    subquery_depth = subquery_depth.saturating_sub(1);
                }
            }
            _ => {}
        }
        (pos, word, paren_stack.len(), subquery_depth)
    })
}

fn extract_select_reads(
    sql: &str,
    tables: &BTreeMap<String, BTreeSet<String>>,
    reads: &mut BTreeSet<(String, String)>,
    select_star_tables: &mut BTreeSet<String>,
) {
    let tokens = select_tokens(sql);
    for (i, token) in tokens.iter().enumerate() {
        if !token.eq_ignore_ascii_case("SELECT") {
            continue;
        }
        let body = select_body(&tokens[i + 1..]);
        let mut sources = Vec::new();
        let mut in_from = false;
        for (pos, word, depth, _) in select_tokens_with_depth(body) {
            if depth != 0 {
                continue;
            }
            if word.eq_ignore_ascii_case("FROM") || word.eq_ignore_ascii_case("JOIN") {
                in_from = true;
            } else if word != "," || !in_from {
                if ["ON", "WHERE", "GROUP", "ORDER", "HAVING", "LIMIT"]
                    .iter()
                    .any(|kw| word.eq_ignore_ascii_case(kw))
                {
                    in_from = false;
                }
                continue;
            }
            let mut name = pos + 1;
            if body.get(name + 1) == Some(&".") {
                name += 2;
            }
            let Some(table) = body
                .get(name)
                .and_then(|t| tables.get_key_value(strip_sql_ident_quotes(t)))
            else {
                continue;
            };
            let after_name = name + 1;
            let alias = if body
                .get(after_name)
                .is_some_and(|t| t.eq_ignore_ascii_case("AS"))
            {
                after_name + 1
            } else {
                after_name
            };
            sources.push((table, name, alias));
        }
        for (pos, word, _, subquery_depth) in select_tokens_with_depth(body) {
            let previous = pos.checked_sub(1).map(|index| body[index]);
            if word.starts_with('\'')
                || matches!(body.get(pos + 1), Some(&"." | &"("))
                || matches!(previous, Some(":" | "@" | "$"))
                || previous.is_some_and(|t| t.eq_ignore_ascii_case("AS"))
                || sources
                    .iter()
                    .any(|(_, name, alias)| pos == *name || pos == *alias)
            {
                continue;
            }
            let qualifier = pos
                .checked_sub(2)
                .filter(|_| previous == Some("."))
                .map(|index| strip_sql_ident_quotes(body[index]));
            if subquery_depth != 0 && qualifier.is_none() {
                continue;
            }
            let wildcard = word == "*"
                && (matches!(previous, None | Some("." | ","))
                    || previous.is_some_and(|t| {
                        t.eq_ignore_ascii_case("DISTINCT") || t.eq_ignore_ascii_case("ALL")
                    }));
            for &((table, cols), _, alias) in &sources {
                if let Some(q) = qualifier
                    && !table.eq_ignore_ascii_case(q)
                    && !body
                        .get(alias)
                        .is_some_and(|a| strip_sql_ident_quotes(a).eq_ignore_ascii_case(q))
                {
                    continue;
                }
                let col = strip_sql_ident_quotes(word);
                if wildcard {
                    select_star_tables.insert(table.clone());
                } else if cols.contains(col) {
                    reads.insert((table.clone(), col.to_owned()));
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct WrittenSettingCandidate {
    path: String,
    line: usize,
    mapped_field: Option<String>,
}

fn collect_dead_setting_keys(
    repo_root: &Path,
    files: &[RustFileSummary],
    findings: &mut Vec<DeadWriteFinding>,
) -> Result<(), String> {
    let mut candidates: BTreeMap<String, WrittenSettingCandidate> = BTreeMap::new();
    let mut mapped_struct_fields: BTreeMap<String, String> = BTreeMap::new();
    let mut settings_reader_literals: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut settings_fn_edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    let mut external_strings_by_file: Vec<&BTreeSet<String>> = Vec::new();
    let mut external_field_accesses: BTreeSet<&str> = BTreeSet::new();
    let mut external_fn_refs: BTreeSet<&str> = BTreeSet::new();

    for file in files {
        if let Some(summary) = &file.settings_rs {
            for (k, v) in &summary.candidates {
                candidates
                    .entry(k.clone())
                    .and_modify(|c| {
                        if v.mapped_field.is_some() {
                            c.mapped_field = v.mapped_field.clone();
                        }
                    })
                    .or_insert_with(|| v.clone());
            }
            mapped_struct_fields.extend(
                summary
                    .mapped_struct_fields
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
            settings_reader_literals.extend(
                summary
                    .settings_reader_literals
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
            settings_fn_edges.extend(
                summary
                    .settings_fn_edges
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
            continue;
        }
        if !file.gpui_settings_writes.is_empty() {
            for (k, v) in &file.gpui_settings_writes {
                candidates.entry(k.clone()).or_insert_with(|| v.clone());
            }
            continue;
        }
        if let Some(file_strings) = &file.external_strings {
            external_strings_by_file.push(file_strings);
            external_field_accesses.extend(file.external_field_accesses.iter().map(String::as_str));
            external_fn_refs.extend(file.prod_refs.iter().map(String::as_str));
        }
    }

    collect_web_settings_writes(repo_root, &mut candidates)?;

    let mut reachable_settings_readers = BTreeSet::new();
    let mut worklist: Vec<String> = settings_fn_edges
        .keys()
        .filter(|fn_name| external_fn_refs.contains(fn_name.as_str()))
        .cloned()
        .collect();
    while let Some(cur) = worklist.pop() {
        if !reachable_settings_readers.insert(cur.clone()) {
            continue;
        }
        if let Some(callees) = settings_fn_edges.get(&cur) {
            for callee in callees {
                if !reachable_settings_readers.contains(callee)
                    && settings_fn_edges.contains_key(callee)
                {
                    worklist.push(callee.clone());
                }
            }
        }
    }

    let reader_literals: Vec<_> = reachable_settings_readers
        .iter()
        .filter_map(|name| settings_reader_literals.get(name))
        .collect();

    for (key, cand) in candidates {
        if let Some(field_name) = cand
            .mapped_field
            .as_deref()
            .or_else(|| mapped_struct_fields.get(&key).map(String::as_str))
        {
            if external_field_accesses.contains(field_name) {
                continue;
            }
            if is_key_directly_read_externally(&key, &external_strings_by_file) {
                continue;
            }
            findings.push(DeadWriteFinding {
                key: format!("setting_key:{key}"),
                category: DeadWriteCategory::SettingKey,
                path: cand.path,
                line: cand.line,
                reason: "written_without_prod_reader".to_string(),
            });
            continue;
        }

        if reader_literals
            .iter()
            .any(|lits| literals_read_key(&key, lits))
            || is_key_directly_read_externally(&key, &external_strings_by_file)
            || is_leaf_field_accessed_externally(&key, &external_field_accesses)
        {
            continue;
        }

        findings.push(DeadWriteFinding {
            key: format!("setting_key:{key}"),
            category: DeadWriteCategory::SettingKey,
            path: cand.path,
            line: cand.line,
            reason: "written_without_prod_reader".to_string(),
        });
    }

    Ok(())
}

fn is_key_directly_read_externally(key: &str, files: &[&BTreeSet<String>]) -> bool {
    files.iter().any(|lits| literals_read_key(key, lits))
}

fn literals_read_key(key: &str, literals: &BTreeSet<String>) -> bool {
    literals.contains(key) || key.split('.').all(|part| literals.contains(part))
}

fn is_leaf_field_accessed_externally(key: &str, field_accesses: &BTreeSet<&str>) -> bool {
    let leaf = key.rsplit('.').next().unwrap_or(key);
    let snake = camel_to_snake(leaf);
    if snake.len() < 4
        || matches!(
            snake.as_str(),
            "default" | "model" | "provider" | "jobs" | "enabled" | "version" | "mode" | "preset"
        )
    {
        return false;
    }
    field_accesses.contains(snake.as_str())
}

fn camel_to_snake(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    for (idx, ch) in raw.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn analyze_settings_rs(
    rel: &str,
    items: &[Item],
    candidates: &mut BTreeMap<String, WrittenSettingCandidate>,
    mapped_struct_fields: &mut BTreeMap<String, String>,
    settings_reader_literals: &mut BTreeMap<String, BTreeSet<String>>,
    settings_fn_edges: &mut BTreeMap<String, BTreeSet<String>>,
) {
    let mut settings_structs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for item in items {
        if has_cfg_test_attr(item_attrs(item)) {
            continue;
        }
        if let Item::Struct(item_struct) = item
            && matches!(item_struct.vis, Visibility::Public(_))
            && item_struct.ident.to_string().ends_with("SettingsData")
        {
            let mut fields = BTreeSet::new();
            for field in &item_struct.fields {
                if matches!(field.vis, Visibility::Public(_))
                    && let Some(ident) = &field.ident
                {
                    fields.insert(ident.to_string());
                }
            }
            if fields.len() >= 2 {
                settings_structs.insert(item_struct.ident.to_string(), fields);
            }
        }
    }

    for item in items {
        if has_cfg_test_attr(item_attrs(item)) {
            continue;
        }
        let Item::Fn(item_fn) = item else {
            continue;
        };
        let fn_name = item_fn.sig.ident.to_string();
        let line = item_fn.sig.ident.span().start().line;

        if fn_name == "default_settings_json" {
            let mut keys = Vec::new();
            extract_json_macro_keys_from_block(&item_fn.block, &mut keys);
            for (k, kline) in keys {
                candidates.entry(k).or_insert(WrittenSettingCandidate {
                    path: rel.to_string(),
                    line: kline,
                    mapped_field: None,
                });
            }
            continue;
        }

        let mut collector = RefCollector::new();
        collector.visit_item_fn(item_fn);
        let lits: BTreeSet<String> = collector
            .string_literals
            .iter()
            .map(|(_, s)| s.clone())
            .collect();

        let ret_type_name = return_type_ident(&item_fn.sig.output);
        if let Some(ret_name) = ret_type_name.as_deref()
            && let Some(struct_fields) = settings_structs.get(ret_name)
        {
            let section_opt = find_settings_section_name(&collector.string_literals, struct_fields);
            for field in struct_fields {
                let camel = snake_to_camel(field);
                let key = match &section_opt {
                    Some(sec) => format!("{sec}.{camel}"),
                    None => camel,
                };
                mapped_struct_fields.insert(key.clone(), field.clone());
                candidates
                    .entry(key)
                    .and_modify(|c| c.mapped_field = Some(field.clone()))
                    .or_insert(WrittenSettingCandidate {
                        path: rel.to_string(),
                        line,
                        mapped_field: Some(field.clone()),
                    });
            }
            continue;
        }

        let is_writer_or_validator = fn_name.starts_with("validate_")
            || fn_name.starts_with("normalize_")
            || fn_name.starts_with("merge_")
            || fn_name.starts_with("patch_")
            || fn_name.starts_with("write_settings")
            || fn_name.starts_with("default_");

        if !is_writer_or_validator {
            settings_fn_edges.insert(fn_name.clone(), collector.refs);
            settings_reader_literals.insert(fn_name, lits);
        }
    }
}

fn return_type_ident(ret: &syn::ReturnType) -> Option<String> {
    let syn::ReturnType::Type(_, ty) = ret else {
        return None;
    };
    let syn::Type::Path(tp) = ty.as_ref() else {
        return None;
    };
    tp.path.segments.last().map(|s| s.ident.to_string())
}

fn find_settings_section_name(
    lits: &[(usize, String)],
    struct_fields: &BTreeSet<String>,
) -> Option<String> {
    let field_camels: BTreeSet<String> = struct_fields.iter().map(|f| snake_to_camel(f)).collect();
    for (_, lit) in lits {
        if !field_camels.contains(lit)
            && !lit.is_empty()
            && lit.bytes().all(|b| b.is_ascii_alphanumeric())
            && lit.as_bytes()[0].is_ascii_lowercase()
        {
            return Some(lit.clone());
        }
    }
    None
}

fn snake_to_camel(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut upper_next = false;
    for ch in raw.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

struct JsonMacroKeyVisitor {
    keys: Vec<(String, usize)>,
}

impl<'ast> Visit<'ast> for JsonMacroKeyVisitor {
    fn visit_macro(&mut self, i: &'ast Macro) {
        if i.path.segments.last().is_some_and(|s| s.ident == "json") {
            extract_json_keys_from_tokens(i.tokens.clone(), "", &mut self.keys);
        }
    }
}

fn extract_json_macro_keys_from_block(block: &syn::Block, out: &mut Vec<(String, usize)>) {
    let mut v = JsonMacroKeyVisitor { keys: Vec::new() };
    v.visit_block(block);
    out.extend(v.keys);
}

fn extract_gpui_settings_writes(
    rel: &str,
    items: &[Item],
    candidates: &mut BTreeMap<String, WrittenSettingCandidate>,
) {
    let mut keys = Vec::new();
    for item in items {
        if has_cfg_test_attr(item_attrs(item)) {
            continue;
        }
        let mut v = JsonMacroKeyVisitor { keys: Vec::new() };
        v.visit_item(item);
        keys.extend(v.keys);
    }
    for (key, line) in keys {
        if is_plausible_setting_key(&key) {
            candidates.entry(key).or_insert(WrittenSettingCandidate {
                path: rel.to_string(),
                line,
                mapped_field: None,
            });
        }
    }
}

fn extract_json_keys_from_tokens(
    stream: TokenStream,
    prefix: &str,
    out: &mut Vec<(String, usize)>,
) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    if tokens.len() == 1
        && let TokenTree::Group(g) = &tokens[0]
        && g.delimiter() == Delimiter::Brace
    {
        extract_json_keys_from_tokens(g.stream(), prefix, out);
        return;
    }

    let mut i = 0usize;
    while i < tokens.len() {
        let key_opt = match &tokens[i] {
            TokenTree::Literal(lit) => syn::parse2::<Lit>(TokenTree::Literal(lit.clone()).into())
                .ok()
                .and_then(|l| match l {
                    Lit::Str(s) => Some((s.value(), lit.span().start().line)),
                    _ => None,
                }),
            _ => None,
        };
        if let Some((key, line)) = key_opt
            && tokens
                .get(i + 1)
                .is_some_and(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ':'))
        {
            let full_key = if prefix.is_empty() {
                key
            } else {
                format!("{prefix}.{key}")
            };
            if let Some(val_tt) = tokens.get(i + 2) {
                match val_tt {
                    TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                        if inner.is_empty() || !brace_has_static_string_keys(&inner) {
                            out.push((full_key, line));
                        } else {
                            extract_json_keys_from_tokens(g.stream(), &full_key, out);
                        }
                    }
                    _ => {
                        out.push((full_key, line));
                    }
                }
            }
            i += 3;
            while i < tokens.len()
                && !matches!(&tokens[i], TokenTree::Punct(p) if p.as_char() == ',')
            {
                i += 1;
            }
            if i < tokens.len() {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
}

fn brace_has_static_string_keys(tokens: &[TokenTree]) -> bool {
    let mut i = 0usize;
    while i + 1 < tokens.len() {
        if let TokenTree::Literal(lit) = &tokens[i]
            && syn::parse2::<Lit>(TokenTree::Literal(lit.clone()).into())
                .is_ok_and(|l| matches!(l, Lit::Str(_)))
            && matches!(&tokens[i + 1], TokenTree::Punct(p) if p.as_char() == ':')
        {
            return true;
        }
        i += 1;
    }
    false
}

fn collect_web_settings_writes(
    repo_root: &Path,
    candidates: &mut BTreeMap<String, WrittenSettingCandidate>,
) -> Result<(), String> {
    let mut web_files = Vec::new();
    let settings_comp_dir = repo_root.join("app/apps/web/src/components/settings");
    if settings_comp_dir.is_dir() {
        web_files.extend(walk_files(&settings_comp_dir, &["ts", "tsx"]));
    }
    let settings_route = repo_root.join("app/apps/web/src/routes/settings.tsx");
    if settings_route.is_file() {
        web_files.push(settings_route);
    }

    let entries: Vec<(String, PathBuf)> = web_files
        .into_iter()
        .map(|path| (to_rel_posix(&path, repo_root), path))
        .filter(|(rel, _)| !rel.contains(".test.") && !rel.contains(".spec."))
        .collect();

    let per_file = crate::wiring_inventory::map_parallel_bounded(&entries, &|(rel, path)| {
        let raw = fs::read_to_string(path).map_err(|err| format!("failed to read {rel}: {err}"))?;
        let lang = Language::from_path(rel).unwrap_or(Language::TsJs { is_jsx: true });
        let lexed = lex_code_scan(lang, &raw);
        let code = &lexed.code_only;
        let mut found = Vec::new();
        for (key, offset) in extract_ts_update_keys(code) {
            if is_plausible_setting_key(&key) {
                found.push((key, lexed.line_of_offset(offset)));
            }
        }
        Ok::<_, String>((rel.clone(), found))
    })?;

    for (rel, found) in per_file {
        for (key, line) in found {
            candidates.entry(key).or_insert(WrittenSettingCandidate {
                path: rel.clone(),
                line,
                mapped_field: None,
            });
        }
    }
    Ok(())
}

fn is_plausible_setting_key(key: &str) -> bool {
    let first = key.split('.').next().unwrap_or("");
    matches!(
        first,
        "af" | "appearance"
            | "autonomy"
            | "factory"
            | "locale"
            | "projects"
            | "providers"
            | "responseStyle"
            | "selfImprovement"
            | "sessions"
            | "setup"
            | "setupCompleted"
            | "theme"
            | "usage"
            | "utilityModel"
            | "version"
            | "worktrees"
    )
}

fn extract_ts_update_keys(code: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = code[pos..].find("update(") {
        let call_start = pos + rel;
        let boundary_ok = call_start == 0
            || !(bytes[call_start - 1].is_ascii_alphanumeric()
                || bytes[call_start - 1] == b'_'
                || bytes[call_start - 1] == b'.');
        pos = call_start + "update(".len();
        if !boundary_ok {
            continue;
        }
        let mut cur = pos;
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        if bytes.get(cur) == Some(&b'{')
            && let Some(close) = find_matching_brace(code, cur)
        {
            parse_ts_object_keys(code, cur + 1, close, "", &mut out);
        }
    }
    out
}

fn find_matching_brace(code: &str, open: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate().skip(open) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_ts_object_keys(
    code: &str,
    start: usize,
    end: usize,
    prefix: &str,
    out: &mut Vec<(String, usize)>,
) {
    let bytes = code.as_bytes();
    let mut i = start;
    while i < end {
        while i < end && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= end {
            break;
        }
        if bytes[i] == b'.' && code[i..end].starts_with("...") {
            i = skip_ts_value(code, i, end);
            continue;
        }
        if bytes[i] == b'[' {
            i = skip_ts_value(code, i, end);
            continue;
        }
        let key_start = i;
        let key = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            let s = i;
            while i < end && bytes[i] != q {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            let val = code[s..i.min(end)].to_string();
            i = (i + 1).min(end);
            val
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let s = i;
            while i < end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            code[s..i].to_string()
        } else {
            i += 1;
            continue;
        };

        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if key.is_empty() {
            continue;
        }
        let full_key = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        if i < end && bytes[i] == b':' {
            i += 1;
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < end
                && bytes[i] == b'{'
                && let Some(close) = find_matching_brace(code, i)
                && close <= end
            {
                let before = out.len();
                parse_ts_object_keys(code, i + 1, close, &full_key, out);
                if out.len() == before {
                    out.push((full_key, key_start));
                }
                i = close + 1;
                continue;
            }
            out.push((full_key, key_start));
            i = skip_ts_value(code, i, end);
        } else {
            out.push((full_key, key_start));
        }
    }
}

fn skip_ts_value(code: &str, mut i: usize, end: usize) -> usize {
    let bytes = code.as_bytes();
    let mut brace = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    while i < end {
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b',' if brace == 0 && paren == 0 && bracket == 0 => return i + 1,
            _ => {}
        }
        i += 1;
    }
    end
}

fn walk_files(root: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if ft.is_dir() {
                if !WALK_SKIP_DIRS.contains(&name_str.as_ref()) {
                    stack.push(path);
                }
            } else if ft.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| exts.contains(&e))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn to_rel_posix(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .map_err(|err| format!("failed to run git {}: {err}", args.join(" ")))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_show_optional(
    repo_root: &Path,
    git_ref: &str,
    rel_path: &str,
) -> Result<Option<String>, String> {
    let obj = format!("{git_ref}:{rel_path}");
    let exists = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["cat-file", "-e", &obj])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .map_err(|err| format!("failed to run git cat-file -e {obj}: {err}"))?;
    if !exists.status.success() {
        return Ok(None);
    }
    let raw = run_git(repo_root, &["-c", "core.quotepath=false", "show", &obj])?;
    Ok(Some(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_select_only_reads_source_columns() {
        let tables = BTreeMap::from([
            (
                "sample_items".to_owned(),
                BTreeSet::from(["id".to_owned(), "dead_notes".to_owned()]),
            ),
            (
                "incoming".to_owned(),
                BTreeSet::from(["id".to_owned(), "dead_notes".to_owned(), "ready".to_owned()]),
            ),
            (
                "approved".to_owned(),
                BTreeSet::from(["item_id".to_owned()]),
            ),
        ]);
        let mut scan = SqlColumnScan {
            tables: &tables,
            writes: BTreeMap::new(),
            reads: BTreeSet::new(),
            select_star_tables: BTreeSet::new(),
        };
        let sql = "INSERT INTO sample_items (id, dead_notes) SELECT ?1, ?2";
        let words = tokenize_sql_words(sql);
        extract_insert_writes(sql, &words, "items.rs", 1, &mut scan);
        extract_select_reads(
            sql,
            scan.tables,
            &mut scan.reads,
            &mut scan.select_star_tables,
        );
        assert!(
            scan.writes
                .contains_key(&("sample_items".to_owned(), "dead_notes".to_owned()))
        );
        assert!(scan.reads.is_empty());
        let sql = "INSERT INTO sample_items (id, dead_notes)
                   SELECT src.id, src.dead_notes FROM incoming AS src
                   JOIN approved ON approved.item_id = src.id
                   JOIN sample_items AS dest ON dest.id = src.id WHERE ready";
        extract_select_reads(
            sql,
            scan.tables,
            &mut scan.reads,
            &mut scan.select_star_tables,
        );
        assert_eq!(
            scan.reads,
            BTreeSet::from([
                ("incoming".to_owned(), "id".to_owned()),
                ("incoming".to_owned(), "dead_notes".to_owned()),
                ("sample_items".to_owned(), "id".to_owned()),
                ("incoming".to_owned(), "ready".to_owned()),
                ("approved".to_owned(), "item_id".to_owned()),
            ])
        );
        assert!(scan.select_star_tables.is_empty());
    }

    fn select_reads(sql: &str) -> BTreeSet<(String, String)> {
        let columns = BTreeSet::from(["id".to_string(), "dead_notes".to_string()]);
        let tables = ["sample_items", "incoming", "other"]
            .map(|name| (name.to_string(), columns.clone()))
            .into();
        let mut reads = BTreeSet::new();
        extract_select_reads(sql, &tables, &mut reads, &mut BTreeSet::new());
        reads
    }

    #[test]
    fn subqueries_keep_sources_and_unqualified_columns_local() {
        let reads = select_reads(
            "INSERT INTO sample_items (id, dead_notes)
            SELECT id, dead_notes FROM incoming WHERE NOT EXISTS
            (SELECT 1 FROM sample_items WHERE sample_items.id = incoming.id)",
        );
        assert!(reads.contains(&("incoming".into(), "dead_notes".into())));
        assert!(!reads.contains(&("sample_items".into(), "dead_notes".into())));
        let reads = select_reads(
            "SELECT 1 FROM sample_items AS outer_row WHERE EXISTS
            (SELECT dead_notes FROM incoming WHERE incoming.id = outer_row.id)",
        );
        assert_eq!(
            reads,
            [
                ("sample_items".into(), "id".into()),
                ("incoming".into(), "dead_notes".into()),
                ("incoming".into(), "id".into())
            ]
            .into()
        );
    }

    #[test]
    fn join_predicate_function_arguments_are_not_sources() {
        let reads = select_reads(
            "SELECT dead_notes FROM incoming JOIN other ON fn(other.id, sample_items)",
        );
        assert!(reads.contains(&("other".into(), "id".into())));
        assert!(!reads.contains(&("sample_items".into(), "dead_notes".into())));
    }

    #[test]
    fn stripping_sql_comments_preserves_utf8() {
        assert_eq!(
            strip_sql_comments("SELECT '한글'/*주석*/ FROM café --끝\n"),
            "SELECT '한글'  FROM café \n"
        );
    }

    #[test]
    fn function_calls_and_parenthesized_where_predicates_still_count_as_reads() {
        let reads = select_reads(
            "SELECT COALESCE(dead_notes, '') FROM sample_items WHERE (?1 IS NULL OR id = ?1)",
        );
        assert!(reads.contains(&("sample_items".into(), "dead_notes".into())));
        assert!(reads.contains(&("sample_items".into(), "id".into())));
    }
}
