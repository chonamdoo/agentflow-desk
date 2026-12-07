#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::feature_map::is_rust_test_file;

pub const DEFAULT_SETTINGS_SOURCE_PATH: &str = "server-rs/crates/af-desk-db/src/settings.rs";
pub const DEFAULT_SETTINGS_FN_NAME: &str = "default_settings_json";
pub const REGISTRY_PATH: &str = "tools/g3-settings-registry.json";
pub const PENDING_PATH: &str = "tools/g3-settings-pending.txt";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsRegistry {
    pub schema_source: String,
    pub schema_function: String,
    pub entries: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryEntry {
    pub key: String,
    pub status: EntryStatus,
    pub consumer_path: Option<String>,
    pub consumer_symbol: Option<String>,
    pub behavior_test_path: Option<String>,
    pub behavior_test_symbol: Option<String>,
    pub g_id: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    Verified,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateReport {
    pub ok: bool,
    pub total_keys: usize,
    pub verified_count: usize,
    pub pending_count: usize,
    pub base_pending_count: Option<usize>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingEntry {
    g_id: String,
    key: String,
    reason: String,
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut repo_root = PathBuf::from(".");
    let mut base_ref: Option<String> = None;
    let mut json_out = false;
    let mut i = 0usize;

    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(stderr, "ERROR: --repo-root requires a path");
                    return 2;
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--base" => {
                let Some(val) = args
                    .get(i + 1)
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                else {
                    let _ = writeln!(stderr, "ERROR: --base requires a valid git ref");
                    return 2;
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools settings-effect-gate [--repo-root <path>] [--base <git-ref>] [--json]"
                );
                return 0;
            }
            other => {
                let _ = writeln!(stderr, "ERROR: unknown argument: {other}");
                return 2;
            }
        }
    }

    let report = check_repo(&repo_root, base_ref.as_deref());
    if json_out {
        match serde_json::to_string_pretty(&report) {
            Ok(serialized) => {
                let _ = writeln!(stdout, "{serialized}");
            }
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: failed to serialize report: {err}");
                return 1;
            }
        }
    } else if report.ok {
        let _ = writeln!(
            stdout,
            "g3-settings-gate PASS: verified={} pending={} total={}",
            report.verified_count, report.pending_count, report.total_keys
        );
    } else {
        for err in &report.errors {
            let _ = writeln!(stderr, "g3-settings-gate FAIL: {err}");
        }
    }
    if report.ok { 0 } else { 1 }
}

pub fn check_repo(repo_root: &Path, base_ref: Option<&str>) -> GateReport {
    let mut errors = Vec::new();
    let canon_root = match fs::canonicalize(repo_root) {
        Ok(p) => p,
        Err(err) => {
            errors.push(format!("failed to canonicalize repo root: {err}"));
            return GateReport {
                ok: false,
                total_keys: 0,
                verified_count: 0,
                pending_count: 0,
                base_pending_count: None,
                errors,
            };
        }
    };

    let schema_keys =
        match read_safe_repo_file(&canon_root, repo_root, DEFAULT_SETTINGS_SOURCE_PATH) {
            Ok((_, src)) => extract_persisted_settings_keys(&src).unwrap_or_else(|err| {
                errors.push(format!("{DEFAULT_SETTINGS_SOURCE_PATH}: {err}"));
                BTreeSet::new()
            }),
            Err(err) => {
                errors.push(format!(
                    "schema source {DEFAULT_SETTINGS_SOURCE_PATH}: {err}"
                ));
                BTreeSet::new()
            }
        };

    let registry: Option<SettingsRegistry> =
        match read_safe_repo_file(&canon_root, repo_root, REGISTRY_PATH) {
            Ok((_, raw)) => serde_json::from_str::<SettingsRegistry>(&raw)
                .map(Some)
                .unwrap_or_else(|err| {
                    errors.push(format!("failed to parse {REGISTRY_PATH}: {err}"));
                    None
                }),
            Err(err) => {
                errors.push(format!("{REGISTRY_PATH}: {err}"));
                None
            }
        };

    let pending_entries = match read_safe_repo_file(&canon_root, repo_root, PENDING_PATH) {
        Ok((_, raw)) => parse_pending_list(&raw, PENDING_PATH, &mut errors),
        Err(err) => {
            errors.push(format!("{PENDING_PATH}: {err}"));
            Vec::new()
        }
    };

    let mut verified_count = 0usize;
    let mut pending_registry: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_registry_keys = BTreeSet::new();

    if let Some(reg) = registry.as_ref() {
        if reg.schema_source != DEFAULT_SETTINGS_SOURCE_PATH {
            errors.push(format!(
                "{REGISTRY_PATH}: schemaSource must equal {DEFAULT_SETTINGS_SOURCE_PATH}, got {}",
                reg.schema_source
            ));
        }
        if reg.schema_function != DEFAULT_SETTINGS_FN_NAME {
            errors.push(format!(
                "{REGISTRY_PATH}: schemaFunction must equal {DEFAULT_SETTINGS_FN_NAME}, got {}",
                reg.schema_function
            ));
        }
        for entry in &reg.entries {
            if !seen_registry_keys.insert(entry.key.clone()) {
                errors.push(format!(
                    "{REGISTRY_PATH}: duplicate entry for `{}`",
                    entry.key
                ));
                continue;
            }
            match entry.status {
                EntryStatus::Verified => {
                    verified_count += 1;
                    verify_verified_entry(&canon_root, repo_root, entry, &mut errors);
                }
                EntryStatus::Pending => {
                    verify_pending_entry(entry, &mut pending_registry, &mut errors);
                }
            }
        }
        if !schema_keys.is_empty() {
            for key in schema_keys.difference(&seen_registry_keys) {
                errors.push(format!(
                    "unregistered persisted setting `{key}` in {DEFAULT_SETTINGS_SOURCE_PATH}"
                ));
            }
            for key in seen_registry_keys.difference(&schema_keys) {
                errors.push(format!(
                    "stale registry entry `{key}` in {REGISTRY_PATH} not found in {DEFAULT_SETTINGS_FN_NAME}"
                ));
            }
        }
    }

    let pending_file_map: BTreeMap<String, String> = pending_entries
        .iter()
        .map(|item| (item.g_id.clone(), item.key.clone()))
        .collect();
    for (g_id, key) in &pending_registry {
        match pending_file_map.get(g_id) {
            Some(file_key) if file_key == key => {}
            Some(file_key) => errors.push(format!(
                "{PENDING_PATH}: `{g_id}` maps to `{file_key}` but {REGISTRY_PATH} maps it to `{key}`"
            )),
            None => errors.push(format!(
                "{PENDING_PATH}: missing pending ID `{g_id}` for `{key}` declared in {REGISTRY_PATH}"
            )),
        }
    }
    for (g_id, key) in &pending_file_map {
        if !pending_registry.contains_key(g_id) {
            errors.push(format!(
                "stale allowlist entry `{g_id}` (`{key}`) in {PENDING_PATH} is not marked pending in {REGISTRY_PATH}"
            ));
        }
    }

    let base_pending_count = base_ref.and_then(|base| {
        check_shrink_only_against_base(repo_root, base, &pending_file_map, &mut errors)
    });

    GateReport {
        ok: errors.is_empty(),
        total_keys: schema_keys.len(),
        verified_count,
        pending_count: pending_entries.len(),
        base_pending_count,
        errors,
    }
}

fn read_safe_repo_file(
    canon_root: &Path,
    repo_root: &Path,
    rel: &str,
) -> Result<(String, String), String> {
    if !is_safe_rel_path(rel) {
        return Err(format!("unsafe relative path `{rel}`"));
    }
    let joined = repo_root.join(rel);
    let meta = fs::symlink_metadata(&joined).map_err(|e| format!("missing `{rel}`: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("symlink path `{rel}` is not allowed"));
    }
    let canon_file =
        fs::canonicalize(&joined).map_err(|e| format!("canonicalize `{rel}` failed: {e}"))?;
    let rel_canon = canon_file
        .strip_prefix(canon_root)
        .map_err(|_| format!("path `{rel}` escapes repository root"))?;
    let canon_posix = rel_canon.to_string_lossy().replace('\\', "/");
    let content = fs::read_to_string(&canon_file).map_err(|e| format!("read failed: {e}"))?;
    Ok((canon_posix, content))
}

fn require_non_empty<'a>(
    opt: &'a Option<String>,
    key: &str,
    field: &str,
    errors: &mut Vec<String>,
) -> Option<&'a str> {
    let val = opt.as_deref().filter(|s| !s.is_empty());
    if val.is_none() {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{key}` missing {field}"
        ));
    }
    val
}

fn verify_verified_entry(
    canon_root: &Path,
    repo_root: &Path,
    entry: &RegistryEntry,
    errors: &mut Vec<String>,
) {
    if entry.g_id.is_some() {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{}` must not declare gId",
            entry.key
        ));
    }
    let Some(consumer_path) =
        require_non_empty(&entry.consumer_path, &entry.key, "consumerPath", errors)
    else {
        return;
    };
    let Some(consumer_symbol) =
        require_non_empty(&entry.consumer_symbol, &entry.key, "consumerSymbol", errors)
    else {
        return;
    };
    let Some(test_path) = require_non_empty(
        &entry.behavior_test_path,
        &entry.key,
        "behaviorTestPath",
        errors,
    ) else {
        return;
    };
    let Some(test_symbol) = require_non_empty(
        &entry.behavior_test_symbol,
        &entry.key,
        "behaviorTestSymbol",
        errors,
    ) else {
        return;
    };

    if is_test_source_path(consumer_path) {
        errors.push(format!(
            "{REGISTRY_PATH}: consumerPath `{consumer_path}` for `{}` must be production code",
            entry.key
        ));
    } else {
        match read_safe_repo_file(canon_root, repo_root, consumer_path) {
            Ok((canon_rel, raw)) if is_test_source_path(&canon_rel) => errors.push(format!(
                "{REGISTRY_PATH}: canonical consumerPath `{canon_rel}` for `{}` is a test file",
                entry.key
            )),
            Ok((canon_rel, raw)) => {
                let prod_src = if canon_rel.ends_with(".rs") {
                    split_rust_prod_and_test(&raw).0
                } else {
                    strip_js_comments(&raw)
                };
                if !contains_code_identifier(&prod_src, consumer_symbol) {
                    errors.push(format!(
                        "consumer symbol `{consumer_symbol}` not found in production code `{consumer_path}` for `{}`",
                        entry.key
                    ));
                }
            }
            Err(err) => errors.push(format!(
                "invalid consumerPath `{consumer_path}` for `{}`: {err}",
                entry.key
            )),
        }
    }

    match read_safe_repo_file(canon_root, repo_root, test_path) {
        Ok((canon_rel, raw)) => {
            let ok = if canon_rel.ends_with(".rs") {
                let region = if is_rust_test_file(&canon_rel) {
                    raw
                } else {
                    split_rust_prod_and_test(&raw).1
                };
                has_rust_test_fn(&region, test_symbol)
            } else {
                is_test_source_path(&canon_rel) && has_js_test_case(&raw, test_symbol)
            };
            if !ok {
                errors.push(format!(
                    "behavior test symbol `{test_symbol}` not found as active test in `{test_path}` for `{}`",
                    entry.key
                ));
            }
        }
        Err(err) => errors.push(format!(
            "invalid behaviorTestPath `{test_path}` for `{}`: {err}",
            entry.key
        )),
    }
}

fn verify_pending_entry(
    entry: &RegistryEntry,
    pending_registry: &mut BTreeMap<String, String>,
    errors: &mut Vec<String>,
) {
    let Some(g_id) = entry
        .g_id
        .as_deref()
        .filter(|s| parse_g_id_num(s).is_some())
    else {
        errors.push(format!(
            "{REGISTRY_PATH}: pending key `{}` requires gId matching G3-NNN",
            entry.key
        ));
        return;
    };
    if entry.reason.as_deref().is_none_or(|s| s.trim().is_empty()) {
        errors.push(format!(
            "{REGISTRY_PATH}: pending key `{}` missing non-empty reason",
            entry.key
        ));
    }
    if let Some(prev_key) = pending_registry.insert(g_id.to_string(), entry.key.clone()) {
        errors.push(format!(
            "{REGISTRY_PATH}: duplicate pending gId `{g_id}` on `{prev_key}` and `{}`",
            entry.key
        ));
    }
}

fn parse_pending_list(raw: &str, label: &str, errors: &mut Vec<String>) -> Vec<PendingEntry> {
    let mut entries = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut prev_num: Option<(u64, String)> = None;
    for (idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let line_no = idx + 1;
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 3 || cols.iter().any(|c| c.trim().is_empty()) {
            errors.push(format!("{label}:{line_no}: expected 3 non-empty tab-separated columns (G3-NNN<TAB>key<TAB>reason)"));
            continue;
        }
        let (g_id, key, reason) = (cols[0].trim(), cols[1].trim(), cols[2].trim());
        let Some(num) = parse_g_id_num(g_id) else {
            errors.push(format!(
                "{label}:{line_no}: invalid pending ID `{g_id}` (expected G3-NNN)"
            ));
            continue;
        };
        if !seen_ids.insert(g_id.to_string()) {
            errors.push(format!("{label}:{line_no}: duplicate pending ID `{g_id}`"));
            continue;
        }
        if let Some((prev_n, prev_id)) = prev_num.as_ref()
            && num < *prev_n
        {
            errors.push(format!(
                "{label}:{line_no}: pending IDs must be sorted (`{g_id}` follows `{prev_id}`)"
            ));
        }
        prev_num = Some((num, g_id.to_string()));
        entries.push(PendingEntry {
            g_id: g_id.to_string(),
            key: key.to_string(),
            reason: reason.to_string(),
        });
    }
    entries
}

fn run_git_stdout(
    repo_root: &Path,
    args: &[&str],
    err_ctx: &str,
    errors: &mut Vec<String>,
) -> Option<String> {
    match Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
    {
        Ok(out) if out.status.success() => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => {
            errors.push(format!(
                "{err_ctx}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
            None
        }
        Err(err) => {
            errors.push(format!("{err_ctx}: {err}"));
            None
        }
    }
}

fn check_shrink_only_against_base(
    repo_root: &Path,
    base_ref: &str,
    current_map: &BTreeMap<String, String>,
    errors: &mut Vec<String>,
) -> Option<usize> {
    if base_ref.is_empty() || base_ref.starts_with('-') {
        errors.push(format!("invalid git base ref `{base_ref}`"));
        return None;
    }
    let rev_arg = format!("{base_ref}^{{commit}}");
    let base_sha = run_git_stdout(
        repo_root,
        &["rev-parse", "--verify", "--end-of-options", &rev_arg],
        &format!("invalid git base ref `{base_ref}`"),
        errors,
    )?
    .trim()
    .to_string();

    let tree_stdout = run_git_stdout(
        repo_root,
        &[
            "ls-tree",
            "--name-only",
            &base_sha,
            "--",
            PENDING_PATH,
            REGISTRY_PATH,
        ],
        &format!("failed to inspect base tree `{base_sha}`"),
        errors,
    )?;
    let present: BTreeSet<&str> = tree_stdout
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !present.contains(PENDING_PATH) {
        if present.contains(REGISTRY_PATH) {
            errors.push(format!("base commit `{base_ref}` has {REGISTRY_PATH} without {PENDING_PATH}; refusing to bypass shrink-only check"));
        }
        return None;
    }

    let spec = format!("{base_sha}:{PENDING_PATH}");
    let raw_base = run_git_stdout(
        repo_root,
        &["show", &spec],
        &format!("failed to read `{spec}`"),
        errors,
    )?;
    let base_entries = parse_pending_list(&raw_base, &spec, errors);
    let base_map: BTreeMap<String, String> = base_entries
        .iter()
        .map(|i| (i.g_id.clone(), i.key.clone()))
        .collect();

    for (g_id, key) in current_map {
        match base_map.get(g_id) {
            None => errors.push(format!("shrink-only violation against `{base_ref}`: new pending ID `{g_id}` (`{key}`) added in {PENDING_PATH}")),
            Some(base_key) if base_key != key => errors.push(format!("shrink-only violation against `{base_ref}`: pending ID `{g_id}` changed key from `{base_key}` to `{key}`")),
            Some(_) => {}
        }
    }
    Some(base_entries.len())
}

fn parse_g_id_num(s: &str) -> Option<u64> {
    let digits = s.strip_prefix("G3-")?;
    (digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse::<u64>().ok())
        .flatten()
}

fn is_safe_rel_path(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn is_test_source_path(rel: &str) -> bool {
    is_rust_test_file(rel)
        || rel.ends_with(".test.ts")
        || rel.ends_with(".test.tsx")
        || rel.ends_with(".spec.ts")
        || rel.ends_with(".spec.tsx")
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn scan_ident_end(bytes: &[u8], start: usize) -> usize {
    let mut pos = start + 1;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn contains_code_identifier(source: &str, target: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if is_ident_start(bytes[pos]) {
            let end = scan_ident_end(bytes, pos);
            if &source[pos..end] == target {
                return true;
            }
            pos = end;
            continue;
        }
        pos += 1;
    }
    false
}

fn split_rust_prod_and_test(source: &str) -> (String, String) {
    let bytes = source.as_bytes();
    let mut prod = String::with_capacity(source.len());
    let mut test_only = String::new();
    let mut copy_from = 0usize;
    let mut pos = 0usize;

    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos] == b'#' && bytes.get(pos + 1) == Some(&b'[') {
            let attr_start = pos;
            let mut cursor = pos;
            let mut has_cfg_test = false;
            while cursor < bytes.len()
                && bytes[cursor] == b'#'
                && bytes.get(cursor + 1) == Some(&b'[')
            {
                let Some(attr_close) = find_matching_delim(bytes, cursor + 1, b'[', b']') else {
                    break;
                };
                if normalize_attr(&source[cursor..=attr_close]) == "#[cfg(test)]" {
                    has_cfg_test = true;
                }
                cursor = skip_rust_ws_comments(bytes, attr_close + 1);
            }
            if has_cfg_test && let Some(item_end) = find_rust_cfg_test_extent(source, bytes, cursor)
            {
                prod.push_str(&source[copy_from..attr_start]);
                prod.push(' ');
                test_only.push_str(&source[attr_start..=item_end]);
                test_only.push('\n');
                pos = item_end + 1;
                copy_from = pos;
                continue;
            }
            pos = cursor.max(pos + 1);
            continue;
        }
        pos += 1;
    }
    prod.push_str(&source[copy_from..]);
    (prod, test_only)
}

fn find_rust_cfg_test_extent(source: &str, bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = skip_rust_ws_comments(bytes, start);
    let mut first_kw = "";
    let mut is_use = false;
    let mut is_block_item_or_stmt = false;
    if pos < bytes.len() && is_ident_start(bytes[pos]) {
        let mut peek = pos;
        let first_end = scan_ident_end(bytes, peek);
        if &source[peek..first_end] == "pub" {
            peek = skip_rust_ws_comments(bytes, first_end);
            if bytes.get(peek) == Some(&b'(')
                && let Some(p_end) = find_matching_delim(bytes, peek, b'(', b')')
            {
                peek = skip_rust_ws_comments(bytes, p_end + 1);
            }
        }
        if peek < bytes.len() && is_ident_start(bytes[peek]) {
            let kw_end = scan_ident_end(bytes, peek);
            first_kw = &source[peek..kw_end];
            is_use = first_kw == "use";
            is_block_item_or_stmt = matches!(
                first_kw,
                "mod"
                    | "fn"
                    | "async"
                    | "unsafe"
                    | "const"
                    | "extern"
                    | "struct"
                    | "enum"
                    | "trait"
                    | "impl"
                    | "type"
                    | "static"
                    | "use"
                    | "macro_rules"
                    | "if"
                    | "for"
                    | "while"
                    | "loop"
                    | "match"
            );
        }
    } else if bytes.get(pos) == Some(&b'{') {
        is_block_item_or_stmt = true;
    }

    let mut angle_depth = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b';' => return Some(pos),
            b',' if !is_block_item_or_stmt && angle_depth == 0 => return Some(pos),
            b'}' | b')' | b']' => return pos.checked_sub(1),
            b'<' if !is_block_item_or_stmt
                && !bytes[pos..].starts_with(b"<<")
                && bytes.get(pos + 1) != Some(&b'=') =>
            {
                angle_depth += 1;
                pos += 1;
            }
            b'>' if !is_block_item_or_stmt
                && angle_depth > 0
                && !(pos > 0 && bytes[pos - 1] == b'-')
                && !(pos > 0 && bytes[pos - 1] == b'=') =>
            {
                angle_depth -= 1;
                pos += 1;
            }
            b'{' => {
                let end = find_matching_delim(bytes, pos, b'{', b'}')?;
                if is_use || !is_block_item_or_stmt {
                    pos = end + 1;
                    continue;
                }
                if first_kw == "if" {
                    let after = skip_rust_ws_comments(bytes, end + 1);
                    if after < bytes.len() && is_ident_start(bytes[after]) {
                        let next_end = scan_ident_end(bytes, after);
                        if &source[after..next_end] == "else" {
                            pos = next_end;
                            continue;
                        }
                    }
                }
                return Some(end);
            }
            b'(' => {
                pos = find_matching_delim(bytes, pos, b'(', b')')? + 1;
            }
            b'[' => {
                pos = find_matching_delim(bytes, pos, b'[', b']')? + 1;
            }
            _ => pos += 1,
        }
    }
    None
}

fn has_rust_test_fn(test_region: &str, fn_name: &str) -> bool {
    if fn_name.is_empty() {
        return false;
    }
    let bytes = test_region.as_bytes();
    let mut pos = 0usize;
    let mut attrs: Vec<String> = Vec::new();
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos].is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if bytes[pos] == b'#' && bytes.get(pos + 1) == Some(&b'[') {
            let Some(close) = find_matching_delim(bytes, pos + 1, b'[', b']') else {
                break;
            };
            attrs.push(normalize_attr(&test_region[pos..=close]));
            pos = close + 1;
            continue;
        }
        if is_ident_start(bytes[pos]) {
            let end = scan_ident_end(bytes, pos);
            match &test_region[pos..end] {
                "pub" => {
                    let after = skip_rust_ws_comments(bytes, end);
                    pos = if bytes.get(after) == Some(&b'(') {
                        find_matching_delim(bytes, after, b'(', b')').map_or(end, |c| c + 1)
                    } else {
                        end
                    };
                }
                "async" | "unsafe" | "const" => pos = end,
                "extern" => {
                    let after = skip_rust_ws_comments(bytes, end);
                    pos = if bytes.get(after) == Some(&b'"') {
                        skip_rust_string_or_comment(bytes, after).unwrap_or(end)
                    } else {
                        end
                    };
                }
                "fn" => {
                    let after_fn = skip_rust_ws_comments(bytes, end);
                    if after_fn < bytes.len() && is_ident_start(bytes[after_fn]) {
                        let name_end = scan_ident_end(bytes, after_fn);
                        let after_name = skip_rust_ws_comments(bytes, name_end);
                        if bytes.get(after_name) == Some(&b'(')
                            && &test_region[after_fn..name_end] == fn_name
                            && attrs.iter().any(|a| is_attr_kind(a, "test"))
                            && !attrs.iter().any(|a| is_attr_kind(a, "ignore"))
                        {
                            return true;
                        }
                    }
                    attrs.clear();
                    pos = end;
                }
                _ => {
                    attrs.clear();
                    pos = end;
                }
            }
            continue;
        }
        attrs.clear();
        pos += 1;
    }
    false
}

fn normalize_attr(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_comment(bytes, pos) {
            pos = next;
        } else if bytes[pos].is_ascii_whitespace() {
            pos += 1;
        } else if let Some(next) = skip_rust_string_or_char(bytes, pos) {
            out.push_str(&raw[pos..next]);
            pos = next;
        } else {
            let c = raw[pos..].chars().next().unwrap_or('\0');
            out.push(c);
            pos += c.len_utf8();
        }
    }
    out
}

fn is_attr_kind(norm_attr: &str, expected: &str) -> bool {
    let inner = norm_attr
        .strip_prefix("#[")
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(norm_attr);
    let head = inner.split(['(', '=']).next().unwrap_or(inner);
    head == expected || head.ends_with(&format!("::{expected}"))
}

fn strip_js_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_comment(bytes, pos) {
            out.push(' ');
            pos = next;
        } else if let Some(ch) = bytes
            .get(pos)
            .copied()
            .filter(|c| matches!(c, b'"' | b'\'' | b'`'))
        {
            let end = scan_quoted_end(bytes, pos + 1, ch);
            out.push_str(&src[pos..end]);
            pos = end;
        } else {
            let c = src[pos..].chars().next().unwrap_or('\0');
            out.push(c);
            pos += c.len_utf8();
        }
    }
    out
}

fn has_js_test_case(raw: &str, test_symbol: &str) -> bool {
    let clean = strip_js_comments(raw);
    [b'"', b'\'', b'`']
        .into_iter()
        .any(|q| clean.contains(&format!("{}{test_symbol}{}", q as char, q as char)))
}

pub fn extract_persisted_settings_keys(settings_rs_src: &str) -> Result<BTreeSet<String>, String> {
    let prod_only = split_rust_prod_and_test(settings_rs_src).0;
    let bytes = prod_only.as_bytes();
    let fn_pos = find_fn_default_settings_json(&prod_only)
        .ok_or_else(|| format!("missing `{DEFAULT_SETTINGS_FN_NAME}` function"))?;
    let fn_brace = find_next_brace(bytes, fn_pos)
        .ok_or_else(|| format!("missing body brace for `{DEFAULT_SETTINGS_FN_NAME}`"))?;
    let fn_end = find_matching_delim(bytes, fn_brace, b'{', b'}')
        .ok_or_else(|| format!("unclosed body brace for `{DEFAULT_SETTINGS_FN_NAME}`"))?;
    let body = &prod_only[fn_brace..=fn_end];
    let body_bytes = body.as_bytes();
    let json_pos = find_json_macro_object_brace(body)
        .ok_or_else(|| format!("missing `json!({{ ... }})` in `{DEFAULT_SETTINGS_FN_NAME}`"))?;
    let json_end = find_matching_delim(body_bytes, json_pos, b'{', b'}')
        .ok_or_else(|| format!("unclosed `json!({{ ... }})` in `{DEFAULT_SETTINGS_FN_NAME}`"))?;

    let mut keys = BTreeSet::new();
    collect_json_object_keys(&body[json_pos + 1..json_end], "", &mut keys)?;
    if keys.is_empty() {
        return Err(format!(
            "no persisted keys extracted from `{DEFAULT_SETTINGS_FN_NAME}`"
        ));
    }
    Ok(keys)
}

fn find_fn_default_settings_json(src: &str) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if is_ident_start(bytes[pos]) {
            let end = scan_ident_end(bytes, pos);
            if &src[pos..end] == "fn" {
                let ns = skip_rust_ws_comments(bytes, end);
                if ns < bytes.len() && is_ident_start(bytes[ns]) {
                    let ne = scan_ident_end(bytes, ns);
                    if &src[ns..ne] == DEFAULT_SETTINGS_FN_NAME
                        && bytes.get(skip_rust_ws_comments(bytes, ne)) == Some(&b'(')
                    {
                        return Some(pos);
                    }
                }
            }
            pos = end;
            continue;
        }
        pos += 1;
    }
    None
}

fn find_next_brace(bytes: &[u8], mut pos: usize) -> Option<usize> {
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
        } else if bytes[pos] == b'{' {
            return Some(pos);
        } else {
            pos += 1;
        }
    }
    None
}

fn find_json_macro_object_brace(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos..].starts_with(b"json!") && (pos == 0 || !is_ident_byte(bytes[pos - 1])) {
            let after_macro = skip_rust_ws_comments(bytes, pos + 5);
            if bytes.get(after_macro) == Some(&b'(') {
                let obj_start = skip_rust_ws_comments(bytes, after_macro + 1);
                if bytes.get(obj_start) == Some(&b'{') {
                    return Some(obj_start);
                }
            }
        }
        pos += 1;
    }
    None
}

fn collect_json_object_keys(
    inner: &str,
    prefix: &str,
    out: &mut BTreeSet<String>,
) -> Result<(), String> {
    let bytes = inner.as_bytes();
    let mut pos = skip_rust_ws_comments(bytes, 0);
    while pos < bytes.len() {
        let (key, after_key) = parse_json_string(inner, pos)?;
        let colon_pos = skip_rust_ws_comments(bytes, after_key);
        if bytes.get(colon_pos) != Some(&b':') {
            return Err(format!("expected `:` after settings key `{key}`"));
        }
        let val_start = skip_rust_ws_comments(bytes, colon_pos + 1);
        if val_start >= bytes.len() {
            return Err(format!("missing value for settings key `{key}`"));
        }
        let full_key = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        let val_end = find_top_level_comma_or_end(bytes, val_start)?;
        if let Some((obj_open, obj_close)) =
            find_nested_object_bounds(inner, bytes, val_start, val_end)
        {
            let before = out.len();
            collect_json_object_keys(&inner[obj_open + 1..obj_close], &full_key, out)?;
            if out.len() == before {
                out.insert(full_key);
            }
        } else {
            out.insert(full_key);
        }
        pos = if bytes.get(val_end) == Some(&b',') {
            skip_rust_ws_comments(bytes, val_end + 1)
        } else {
            val_end
        };
    }
    Ok(())
}

fn find_nested_object_bounds(
    src: &str,
    bytes: &[u8],
    val_start: usize,
    val_end: usize,
) -> Option<(usize, usize)> {
    let start = skip_rust_ws_comments(bytes, val_start);
    if start >= val_end {
        return None;
    }
    if bytes[start] == b'{' {
        let close = find_matching_delim(bytes, start, b'{', b'}')?;
        return (skip_rust_ws_comments(bytes, close + 1) == val_end).then_some((start, close));
    }
    if src[start..val_end].starts_with("json!") {
        let after_macro = skip_rust_ws_comments(bytes, start + 5);
        if bytes.get(after_macro) == Some(&b'(') {
            let after_paren = skip_rust_ws_comments(bytes, after_macro + 1);
            if bytes.get(after_paren) == Some(&b'{') {
                let close = find_matching_delim(bytes, after_paren, b'{', b'}')?;
                let paren_close = find_matching_delim(bytes, after_macro, b'(', b')')?;
                if skip_rust_ws_comments(bytes, close + 1) == paren_close
                    && skip_rust_ws_comments(bytes, paren_close + 1) == val_end
                {
                    return Some((after_paren, close));
                }
            }
        }
    }
    None
}

fn parse_json_string(src: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return Err(format!("expected quoted JSON object key near byte {start}"));
    }
    let mut pos = start + 1;
    let mut out = String::new();
    while pos < bytes.len() {
        if bytes[pos] == b'\\' {
            pos += 1;
            if pos >= bytes.len() {
                return Err("unterminated escape in JSON key".to_string());
            }
            out.push(bytes[pos] as char);
            pos += 1;
            continue;
        }
        if bytes[pos] == b'"' {
            return Ok((out, pos + 1));
        }
        let c = src[pos..].chars().next().ok_or("invalid UTF-8 in key")?;
        out.push(c);
        pos += c.len_utf8();
    }
    Err("unterminated JSON string key".to_string())
}

fn find_top_level_comma_or_end(bytes: &[u8], mut pos: usize) -> Result<usize, String> {
    let (mut brace, mut paren, mut bracket) = (0usize, 0usize, 0usize);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b'{' => brace += 1,
            b'}' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' if paren == 0 => return Err("unbalanced `)` inside settings value".to_string()),
            b')' => paren -= 1,
            b'[' => bracket += 1,
            b']' if bracket == 0 => return Err("unbalanced `]` inside settings value".to_string()),
            b']' => bracket -= 1,
            b',' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            _ => {}
        }
        pos += 1;
    }
    if brace != 0 || paren != 0 || bracket != 0 {
        return Err("unclosed delimiter inside settings value".to_string());
    }
    Ok(bytes.len())
}

fn skip_rust_ws_comments(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() {
        if bytes[pos].is_ascii_whitespace() {
            pos += 1;
        } else if let Some(next) = skip_rust_comment(bytes, pos) {
            pos = next;
        } else {
            break;
        }
    }
    pos
}

fn skip_rust_comment(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos..].starts_with(b"//") {
        let mut idx = pos + 2;
        while idx < bytes.len() && bytes[idx] != b'\n' {
            idx += 1;
        }
        return Some(idx);
    }
    if bytes[pos..].starts_with(b"/*") {
        let (mut depth, mut idx) = (1usize, pos + 2);
        while idx + 1 < bytes.len() && depth > 0 {
            if bytes[idx..].starts_with(b"/*") {
                depth += 1;
                idx += 2;
            } else if bytes[idx..].starts_with(b"*/") {
                depth -= 1;
                idx += 2;
            } else {
                idx += 1;
            }
        }
        return Some(if depth == 0 { idx } else { bytes.len() });
    }
    None
}

fn skip_rust_string_or_char(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos] == b'"' {
        return Some(scan_quoted_end(bytes, pos + 1, b'"'));
    }
    let word_start = pos == 0 || !is_ident_byte(bytes[pos - 1]);
    if word_start && (bytes[pos] == b'b' || bytes[pos] == b'c') && bytes.get(pos + 1) == Some(&b'"')
    {
        return Some(scan_quoted_end(bytes, pos + 2, b'"'));
    }
    if word_start
        && bytes[pos] == b'r'
        && let Some(end) = match_raw_string(bytes, pos)
    {
        return Some(end);
    }
    if word_start
        && (bytes[pos] == b'b' || bytes[pos] == b'c')
        && bytes.get(pos + 1) == Some(&b'r')
        && let Some(end) = match_raw_string(bytes, pos + 1)
    {
        return Some(end);
    }
    if word_start
        && bytes[pos] == b'b'
        && bytes.get(pos + 1) == Some(&b'\'')
        && let Some(end) = match_char_literal(bytes, pos + 1)
    {
        return Some(end);
    }
    (bytes[pos] == b'\'')
        .then(|| match_char_literal(bytes, pos))
        .flatten()
}

fn skip_rust_string_or_comment(bytes: &[u8], pos: usize) -> Option<usize> {
    skip_rust_comment(bytes, pos).or_else(|| skip_rust_string_or_char(bytes, pos))
}

fn skip_rust_non_code(bytes: &[u8], pos: usize) -> Option<usize> {
    skip_rust_string_or_comment(bytes, pos)
}

fn scan_quoted_end(bytes: &[u8], mut idx: usize, quote: u8) -> usize {
    while idx < bytes.len() {
        if bytes[idx] == b'\\' {
            idx = (idx + 2).min(bytes.len());
        } else if bytes[idx] == quote {
            return idx + 1;
        } else {
            idx += 1;
        }
    }
    bytes.len()
}

fn match_char_literal(bytes: &[u8], quote_pos: usize) -> Option<usize> {
    if bytes.get(quote_pos) != Some(&b'\'') {
        return None;
    }
    let next = quote_pos + 1;
    let first = *bytes.get(next)?;
    if first == b'\\' {
        let mut idx = next + 2;
        let limit = (next + 12).min(bytes.len());
        while idx < limit && bytes[idx] != b'\n' {
            if bytes[idx] == b'\'' {
                return Some(idx + 1);
            }
            idx += 1;
        }
        return None;
    }
    if first == b'\'' || first == b'\n' {
        return None;
    }
    let ch_len = std::str::from_utf8(&bytes[next..])
        .ok()
        .and_then(|s| s.chars().next())
        .map_or(1, char::len_utf8);
    let close = next + ch_len;
    (bytes.get(close) == Some(&b'\'')).then_some(close + 1)
}

fn match_raw_string(bytes: &[u8], r_pos: usize) -> Option<usize> {
    if bytes.get(r_pos) != Some(&b'r') {
        return None;
    }
    let (mut hashes, mut idx) = (0usize, r_pos + 1);
    while bytes.get(idx) == Some(&b'#') {
        hashes += 1;
        idx += 1;
    }
    if bytes.get(idx) != Some(&b'"') {
        return None;
    }
    idx += 1;
    while idx < bytes.len() {
        if bytes[idx] == b'"' {
            let mut m = 0usize;
            while m < hashes && bytes.get(idx + 1 + m) == Some(&b'#') {
                m += 1;
            }
            if m == hashes {
                return Some(idx + 1 + hashes);
            }
        }
        idx += 1;
    }
    Some(bytes.len())
}

fn find_matching_delim(bytes: &[u8], open_pos: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(open_pos) != Some(&open) {
        return None;
    }
    let (mut depth, mut pos) = (0usize, open_pos);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos] == open {
            depth += 1;
        } else if bytes[pos] == close {
            depth -= 1;
            if depth == 0 {
                return Some(pos);
            }
        }
        pos += 1;
    }
    None
}
