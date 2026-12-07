#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::feature_map::{is_rust_test_file, strip_rust_cfg_test};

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

    let schema_file = repo_root.join(DEFAULT_SETTINGS_SOURCE_PATH);
    let schema_keys = match fs::read_to_string(&schema_file) {
        Ok(src) => match extract_persisted_settings_keys(&src) {
            Ok(keys) => keys,
            Err(err) => {
                errors.push(format!("{DEFAULT_SETTINGS_SOURCE_PATH}: {err}"));
                BTreeSet::new()
            }
        },
        Err(err) => {
            errors.push(format!(
                "failed to read schema source {DEFAULT_SETTINGS_SOURCE_PATH}: {err}"
            ));
            BTreeSet::new()
        }
    };

    let registry_file = repo_root.join(REGISTRY_PATH);
    let registry: Option<SettingsRegistry> = match fs::read_to_string(&registry_file) {
        Ok(raw) => match serde_json::from_str::<SettingsRegistry>(&raw) {
            Ok(parsed) => Some(parsed),
            Err(err) => {
                errors.push(format!("failed to parse {REGISTRY_PATH}: {err}"));
                None
            }
        },
        Err(err) => {
            errors.push(format!("failed to read {REGISTRY_PATH}: {err}"));
            None
        }
    };

    let pending_file = repo_root.join(PENDING_PATH);
    let pending_entries = match fs::read_to_string(&pending_file) {
        Ok(raw) => parse_pending_list(&raw, PENDING_PATH, &mut errors),
        Err(err) => {
            errors.push(format!("failed to read {PENDING_PATH}: {err}"));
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
                    "{REGISTRY_PATH}: duplicate entry for key `{}`",
                    entry.key
                ));
                continue;
            }
            match entry.status {
                EntryStatus::Verified => {
                    verified_count += 1;
                    verify_verified_entry(repo_root, entry, &mut errors);
                }
                EntryStatus::Pending => {
                    verify_pending_entry(entry, &mut pending_registry, &mut errors);
                }
            }
        }

        if !schema_keys.is_empty() {
            for key in &schema_keys {
                if !seen_registry_keys.contains(key) {
                    errors.push(format!(
                        "unregistered persisted setting `{key}` in {DEFAULT_SETTINGS_SOURCE_PATH}"
                    ));
                }
            }
            for key in &seen_registry_keys {
                if !schema_keys.contains(key) {
                    errors.push(format!(
                        "stale registry entry `{key}` in {REGISTRY_PATH} not found in {DEFAULT_SETTINGS_FN_NAME}"
                    ));
                }
            }
        }
    }

    let mut pending_file_map: BTreeMap<String, String> = BTreeMap::new();
    for item in &pending_entries {
        pending_file_map.insert(item.g_id.clone(), item.key.clone());
    }

    for (g_id, key) in &pending_registry {
        match pending_file_map.get(g_id) {
            Some(file_key) if file_key == key => {}
            Some(file_key) => errors.push(format!(
                "{PENDING_PATH}: `{g_id}` maps to key `{file_key}` but {REGISTRY_PATH} maps it to `{key}`"
            )),
            None => errors.push(format!(
                "{PENDING_PATH}: missing pending ID `{g_id}` for key `{key}` declared in {REGISTRY_PATH}"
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

    let base_pending_count = if let Some(base) = base_ref {
        check_shrink_only_against_base(repo_root, base, &pending_file_map, &mut errors)
    } else {
        None
    };

    GateReport {
        ok: errors.is_empty(),
        total_keys: schema_keys.len(),
        verified_count,
        pending_count: pending_entries.len(),
        base_pending_count,
        errors,
    }
}

fn verify_verified_entry(repo_root: &Path, entry: &RegistryEntry, errors: &mut Vec<String>) {
    if entry.g_id.is_some() {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{}` must not declare gId",
            entry.key
        ));
    }

    let Some(consumer_path) = entry.consumer_path.as_deref().filter(|s| !s.is_empty()) else {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{}` missing consumerPath",
            entry.key
        ));
        return;
    };
    let Some(consumer_symbol) = entry.consumer_symbol.as_deref().filter(|s| !s.is_empty()) else {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{}` missing consumerSymbol",
            entry.key
        ));
        return;
    };
    let Some(test_path) = entry
        .behavior_test_path
        .as_deref()
        .filter(|s| !s.is_empty())
    else {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{}` missing behaviorTestPath",
            entry.key
        ));
        return;
    };
    let Some(test_symbol) = entry
        .behavior_test_symbol
        .as_deref()
        .filter(|s| !s.is_empty())
    else {
        errors.push(format!(
            "{REGISTRY_PATH}: verified key `{}` missing behaviorTestSymbol",
            entry.key
        ));
        return;
    };

    if !is_safe_rel_path(consumer_path) {
        errors.push(format!(
            "{REGISTRY_PATH}: invalid consumerPath `{consumer_path}` for `{}`",
            entry.key
        ));
    } else if is_test_source_path(consumer_path) {
        errors.push(format!(
            "{REGISTRY_PATH}: consumerPath `{consumer_path}` for `{}` must be production code",
            entry.key
        ));
    } else {
        let full_consumer = repo_root.join(consumer_path);
        match fs::read_to_string(&full_consumer) {
            Ok(raw) => {
                let prod_src = if consumer_path.ends_with(".rs") {
                    strip_rust_cfg_test(&raw)
                } else {
                    raw
                };
                if !contains_whole_identifier(&prod_src, consumer_symbol) {
                    errors.push(format!(
                        "consumer symbol `{consumer_symbol}` not found in production code `{consumer_path}` for `{}`",
                        entry.key
                    ));
                }
            }
            Err(err) => {
                errors.push(format!(
                    "failed to read consumerPath `{consumer_path}` for `{}`: {err}",
                    entry.key
                ));
            }
        }
    }

    if !is_safe_rel_path(test_path) {
        errors.push(format!(
            "{REGISTRY_PATH}: invalid behaviorTestPath `{test_path}` for `{}`",
            entry.key
        ));
    } else {
        let full_test = repo_root.join(test_path);
        match fs::read_to_string(&full_test) {
            Ok(raw) => {
                let ok = if test_path.ends_with(".rs") {
                    let regions = extract_rust_test_region(&raw, is_rust_test_file(test_path));
                    has_rust_test_fn(&regions, test_symbol)
                } else {
                    is_test_source_path(test_path) && raw.contains(test_symbol)
                };
                if !ok {
                    errors.push(format!(
                        "behavior test symbol `{test_symbol}` not found in `{test_path}` for `{}`",
                        entry.key
                    ));
                }
            }
            Err(err) => {
                errors.push(format!(
                    "failed to read behaviorTestPath `{test_path}` for `{}`: {err}",
                    entry.key
                ));
            }
        }
    }
}

fn verify_pending_entry(
    entry: &RegistryEntry,
    pending_registry: &mut BTreeMap<String, String>,
    errors: &mut Vec<String>,
) {
    let Some(g_id) = entry.g_id.as_deref().filter(|s| is_valid_g_id(s)) else {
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
    let mut prev_id: Option<String> = None;

    for (idx, raw_line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 3 || cols.iter().any(|c| c.trim().is_empty()) {
            errors.push(format!(
                "{label}:{line_no}: expected 3 non-empty tab-separated columns (G3-NNN<TAB>key<TAB>reason)"
            ));
            continue;
        }
        let g_id = cols[0].trim();
        let key = cols[1].trim();
        let reason = cols[2].trim();
        if !is_valid_g_id(g_id) {
            errors.push(format!(
                "{label}:{line_no}: invalid pending ID `{g_id}` (expected G3-NNN)"
            ));
            continue;
        }
        if !seen_ids.insert(g_id.to_string()) {
            errors.push(format!("{label}:{line_no}: duplicate pending ID `{g_id}`"));
            continue;
        }
        if let Some(prev) = prev_id.as_deref()
            && g_id < prev
        {
            errors.push(format!(
                "{label}:{line_no}: pending IDs must be sorted (`{g_id}` follows `{prev}`)"
            ));
        }
        prev_id = Some(g_id.to_string());
        entries.push(PendingEntry {
            g_id: g_id.to_string(),
            key: key.to_string(),
            reason: reason.to_string(),
        });
    }
    entries
}

fn check_shrink_only_against_base(
    repo_root: &Path,
    base_ref: &str,
    current_map: &BTreeMap<String, String>,
    errors: &mut Vec<String>,
) -> Option<usize> {
    let verify_out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")])
        .output();
    match verify_out {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            errors.push(format!("invalid git base ref `{base_ref}`: {msg}"));
            return None;
        }
        Err(err) => {
            errors.push(format!("failed to invoke git for `{base_ref}`: {err}"));
            return None;
        }
    }

    let spec = format!("{base_ref}:{PENDING_PATH}");
    let exists_out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["cat-file", "-e", &spec])
        .output();
    match exists_out {
        Ok(out) if out.status.success() => {}
        Ok(_) => return Some(0),
        Err(err) => {
            errors.push(format!("failed to check base pending file `{spec}`: {err}"));
            return None;
        }
    }

    let show_out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["show", &spec])
        .output();
    let raw_base = match show_out {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(out) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            errors.push(format!("failed to read `{spec}`: {msg}"));
            return None;
        }
        Err(err) => {
            errors.push(format!("failed to execute git show `{spec}`: {err}"));
            return None;
        }
    };

    let mut base_errors = Vec::new();
    let base_entries = parse_pending_list(&raw_base, &spec, &mut base_errors);
    for err in base_errors {
        errors.push(err);
    }
    let mut base_map = BTreeMap::new();
    for item in &base_entries {
        base_map.insert(item.g_id.clone(), item.key.clone());
    }

    for (g_id, key) in current_map {
        match base_map.get(g_id) {
            None => errors.push(format!(
                "shrink-only violation against `{base_ref}`: new pending ID `{g_id}` (`{key}`) added in {PENDING_PATH}"
            )),
            Some(base_key) if base_key != key => errors.push(format!(
                "shrink-only violation against `{base_ref}`: pending ID `{g_id}` changed key from `{base_key}` to `{key}`"
            )),
            Some(_) => {}
        }
    }

    Some(base_entries.len())
}

fn is_valid_g_id(s: &str) -> bool {
    let Some(digits) = s.strip_prefix("G3-") else {
        return false;
    };
    digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') {
        return false;
    }
    let path = Path::new(rel);
    path.components()
        .all(|comp| matches!(comp, Component::Normal(_)))
}

fn is_test_source_path(rel: &str) -> bool {
    is_rust_test_file(rel)
        || rel.ends_with(".test.ts")
        || rel.ends_with(".test.tsx")
        || rel.ends_with(".spec.ts")
        || rel.ends_with(".spec.tsx")
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn contains_whole_identifier(haystack: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let needle = ident.as_bytes();
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(ident) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn extract_rust_test_region(source: &str, whole_file_is_test: bool) -> String {
    if whole_file_is_test {
        return source.to_string();
    }
    let bytes = source.as_bytes();
    let mut collected = String::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'#'
            && let Some(brace_pos) = find_cfg_test_mod_brace(source, pos)
            && let Some(end_pos) = find_matching_delim(bytes, brace_pos, b'{', b'}')
        {
            collected.push_str(&source[brace_pos..=end_pos]);
            collected.push('\n');
            pos = end_pos + 1;
            continue;
        }
        pos += 1;
    }
    collected
}

fn has_rust_test_fn(test_region: &str, fn_name: &str) -> bool {
    if fn_name.is_empty() {
        return false;
    }
    let pattern = format!("fn {fn_name}");
    let bytes = test_region.as_bytes();
    let mut offset = 0usize;
    while let Some(pos) = test_region[offset..].find(&pattern) {
        let abs = offset + pos;
        let left_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]);
        let after = abs + pattern.len();
        let mut cursor = after;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if left_ok && bytes.get(cursor) == Some(&b'(') {
            return true;
        }
        offset = abs + 1;
    }
    false
}

fn find_cfg_test_mod_brace(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if !bytes[start..].starts_with(b"#[cfg(test)]") {
        return None;
    }
    let mut pos = skip_ws_and_comments(bytes, start + b"#[cfg(test)]".len());
    if bytes[pos..].starts_with(b"pub")
        && bytes.get(pos + 3).is_some_and(|b| b.is_ascii_whitespace())
    {
        pos = skip_ws_and_comments(bytes, pos + 3);
    }
    if !bytes[pos..].starts_with(b"mod")
        || !bytes.get(pos + 3).is_some_and(|b| b.is_ascii_whitespace())
    {
        return None;
    }
    pos = skip_ws_and_comments(bytes, pos + 3);
    let name_start = pos;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    if pos == name_start {
        return None;
    }
    pos = skip_ws_and_comments(bytes, pos);
    (bytes.get(pos) == Some(&b'{')).then_some(pos)
}

pub fn extract_persisted_settings_keys(settings_rs_src: &str) -> Result<BTreeSet<String>, String> {
    let bytes = settings_rs_src.as_bytes();
    let fn_pos = find_fn_default_settings_json(settings_rs_src)
        .ok_or_else(|| format!("missing `{DEFAULT_SETTINGS_FN_NAME}` function"))?;
    let fn_brace = find_next_brace(bytes, fn_pos)
        .ok_or_else(|| format!("missing body brace for `{DEFAULT_SETTINGS_FN_NAME}`"))?;
    let fn_end = find_matching_delim(bytes, fn_brace, b'{', b'}')
        .ok_or_else(|| format!("unclosed body brace for `{DEFAULT_SETTINGS_FN_NAME}`"))?;

    let body = &settings_rs_src[fn_brace..=fn_end];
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
    let needle = format!("fn {DEFAULT_SETTINGS_FN_NAME}");
    let bytes = src.as_bytes();
    let mut offset = 0usize;
    while let Some(pos) = src[offset..].find(&needle) {
        let abs = offset + pos;
        let left_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]);
        let after = abs + needle.len();
        let mut cursor = after;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if left_ok && bytes.get(cursor) == Some(&b'(') {
            return Some(abs);
        }
        offset = abs + 1;
    }
    None
}

fn find_next_brace(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    while pos < bytes.len() {
        if let Some(next) = skip_string_or_comment(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos] == b'{' {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

fn find_json_macro_object_brace(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_string_or_comment(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos..].starts_with(b"json!") {
            let after_macro = skip_ws_and_comments(bytes, pos + 5);
            if bytes.get(after_macro) == Some(&b'(') {
                let obj_start = skip_ws_and_comments(bytes, after_macro + 1);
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
    let mut pos = skip_ws_and_comments(bytes, 0);
    while pos < bytes.len() {
        let (key, after_key) = parse_json_string(inner, pos)?;
        let colon_pos = skip_ws_and_comments(bytes, after_key);
        if bytes.get(colon_pos) != Some(&b':') {
            return Err(format!("expected `:` after settings key `{key}`"));
        }
        let val_start = skip_ws_and_comments(bytes, colon_pos + 1);
        if val_start >= bytes.len() {
            return Err(format!("missing value for settings key `{key}`"));
        }
        let full_key = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };

        let val_end = find_top_level_comma_or_end(bytes, val_start)?;
        let val_slice = inner[val_start..val_end].trim();
        if let Some(nested_inner) = unwrap_object_literal(val_slice)? {
            let before = out.len();
            collect_json_object_keys(nested_inner, &full_key, out)?;
            if out.len() == before {
                out.insert(full_key);
            }
        } else {
            out.insert(full_key);
        }

        pos = if bytes.get(val_end) == Some(&b',') {
            skip_ws_and_comments(bytes, val_end + 1)
        } else {
            val_end
        };
    }
    Ok(())
}

fn unwrap_object_literal(val: &str) -> Result<Option<&str>, String> {
    let trimmed = val.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Ok(Some(&trimmed[1..trimmed.len() - 1]));
    }
    if let Some(after_macro) = trimmed.strip_prefix("json!") {
        let after_ws = after_macro.trim();
        if after_ws.starts_with('(') && after_ws.ends_with(')') {
            let inner = after_ws[1..after_ws.len() - 1].trim();
            if inner.starts_with('{') && inner.ends_with('}') {
                return Ok(Some(&inner[1..inner.len() - 1]));
            }
        }
    }
    Ok(None)
}

fn parse_json_string(src: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return Err(format!("expected quoted JSON object key near byte {start}"));
    }
    let mut pos = start + 1;
    let mut out = String::new();
    while pos < bytes.len() {
        let ch = bytes[pos];
        if ch == b'\\' {
            pos += 1;
            if pos >= bytes.len() {
                return Err("unterminated escape in JSON key".to_string());
            }
            out.push(bytes[pos] as char);
            pos += 1;
            continue;
        }
        if ch == b'"' {
            return Ok((out, pos + 1));
        }
        let rest = &src[pos..];
        let c = rest.chars().next().ok_or("invalid UTF-8 in key")?;
        out.push(c);
        pos += c.len_utf8();
    }
    Err("unterminated JSON string key".to_string())
}

fn find_top_level_comma_or_end(bytes: &[u8], start: usize) -> Result<usize, String> {
    let mut pos = start;
    let mut depth_brace = 0usize;
    let mut depth_paren = 0usize;
    let mut depth_bracket = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_string_or_comment(bytes, pos) {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b'{' => depth_brace += 1,
            b'}' => {
                if depth_brace == 0 && depth_paren == 0 && depth_bracket == 0 {
                    return Ok(pos);
                }
                depth_brace = depth_brace.saturating_sub(1);
            }
            b'(' => depth_paren += 1,
            b')' => {
                if depth_paren == 0 {
                    return Err("unbalanced `)` inside settings value".to_string());
                }
                depth_paren -= 1;
            }
            b'[' => depth_bracket += 1,
            b']' => {
                if depth_bracket == 0 {
                    return Err("unbalanced `]` inside settings value".to_string());
                }
                depth_bracket -= 1;
            }
            b',' if depth_brace == 0 && depth_paren == 0 && depth_bracket == 0 => {
                return Ok(pos);
            }
            _ => {}
        }
        pos += 1;
    }
    if depth_brace != 0 || depth_paren != 0 || depth_bracket != 0 {
        return Err("unclosed delimiter inside settings value".to_string());
    }
    Ok(bytes.len())
}

fn skip_ws_and_comments(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() {
        if bytes[pos].is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if bytes[pos..].starts_with(b"//") {
            pos += 2;
            while pos < bytes.len() && bytes[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        if bytes[pos..].starts_with(b"/*") {
            pos += 2;
            while pos + 1 < bytes.len() && !bytes[pos..].starts_with(b"*/") {
                pos += 1;
            }
            pos = (pos + 2).min(bytes.len());
            continue;
        }
        break;
    }
    pos
}

fn skip_string_or_comment(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos..].starts_with(b"//") {
        let mut idx = pos + 2;
        while idx < bytes.len() && bytes[idx] != b'\n' {
            idx += 1;
        }
        return Some(idx);
    }
    if bytes[pos..].starts_with(b"/*") {
        let mut idx = pos + 2;
        while idx + 1 < bytes.len() && !bytes[idx..].starts_with(b"*/") {
            idx += 1;
        }
        return Some((idx + 2).min(bytes.len()));
    }
    if bytes[pos] == b'"' {
        let mut idx = pos + 1;
        while idx < bytes.len() {
            if bytes[idx] == b'\\' {
                idx += 2;
                continue;
            }
            if bytes[idx] == b'"' {
                return Some(idx + 1);
            }
            idx += 1;
        }
        return Some(bytes.len());
    }
    if bytes[pos] == b'r'
        && let Some((end, _)) = match_raw_string(bytes, pos)
    {
        return Some(end);
    }
    None
}

fn match_raw_string(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let mut hashes = 0usize;
    let mut idx = start + 1;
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
            let mut match_hashes = 0usize;
            while match_hashes < hashes && bytes.get(idx + 1 + match_hashes) == Some(&b'#') {
                match_hashes += 1;
            }
            if match_hashes == hashes {
                return Some((idx + 1 + hashes, hashes));
            }
        }
        idx += 1;
    }
    Some((bytes.len(), hashes))
}

fn find_matching_delim(bytes: &[u8], open_pos: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(open_pos) != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut pos = open_pos;
    while pos < bytes.len() {
        if let Some(next) = skip_string_or_comment(bytes, pos) {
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
