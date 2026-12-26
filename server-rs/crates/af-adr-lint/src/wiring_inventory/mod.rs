pub mod cap_guards;
pub mod rust_extract;
#[cfg(test)]
mod tests;
mod web_cap_guards;
mod web_client_bindings;
pub mod web_extract;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use cap_guards::{
    CapabilityGuardAudit, CapabilityGuardBinding, ClientGuardInventory, EntryPointCall,
    EntryPointGuardReport, GuardViolationReason, UnavailableUiBehavior,
    analyze_sources_guard_inventory, capability_enum_variant, collect_repo_guard_inventory,
    verify_unavailable_ui_guards,
};
pub use rust_extract::extract_rust_calls;
pub use web_extract::extract_web_calls;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClientHttpCall {
    pub client: String,
    pub method: String,
    pub path: String,
    pub source_file: String,
    pub line: usize,
}

const GPUI_CRATES_DIR: &str = "experiments/desk-gpui/crates";

pub(crate) fn collect_gpui_src_roots(repo_root: &Path) -> Result<Vec<String>, String> {
    let crates_dir = repo_root.join(GPUI_CRATES_DIR);
    let meta = fs::symlink_metadata(&crates_dir)
        .map_err(|err| format!("missing scan root {GPUI_CRATES_DIR}: {err}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "scan root {GPUI_CRATES_DIR} is not a real directory"
        ));
    }
    let entries = fs::read_dir(&crates_dir)
        .map_err(|err| format!("failed to list {GPUI_CRATES_DIR}: {err}"))?;
    let mut roots = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("dir entry error in {GPUI_CRATES_DIR}: {err}"))?;
        let path = entry.path();
        let entry_meta = fs::symlink_metadata(&path)
            .map_err(|err| format!("failed to stat {}: {err}", path.display()))?;
        if entry_meta.file_type().is_symlink() || !entry_meta.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let src_dir = path.join("src");
        let Ok(src_meta) = fs::symlink_metadata(&src_dir) else {
            continue;
        };
        if !src_meta.file_type().is_symlink() && src_meta.is_dir() {
            roots.push(format!("{GPUI_CRATES_DIR}/{name}/src"));
        }
    }
    roots.sort();
    if roots.is_empty() {
        return Err(format!("no crate src roots under {GPUI_CRATES_DIR}"));
    }
    Ok(roots)
}

pub fn collect_rust_repo_calls(repo_root: &Path) -> Result<Vec<ClientHttpCall>, String> {
    let roots = collect_gpui_src_roots(repo_root)?;
    let root_refs: Vec<&str> = roots.iter().map(String::as_str).collect();
    let files = collect_repo_sources(repo_root, &root_refs, &["rs"], is_skipped_rust_path)?;
    let mut calls = Vec::new();
    for (rel, src) in files {
        calls.extend(extract_rust_calls(&src, &rel)?);
    }
    Ok(dedup_calls(calls))
}

pub fn is_skipped_rust_path(rel: &str) -> bool {
    rel.ends_with("_tests.rs")
        || rel.ends_with("_test.rs")
        || rel.ends_with("/selftest.rs")
        || rel.contains("/tests/")
        || rel.contains("/gallery/")
}

pub fn is_skipped_web_path(rel: &str) -> bool {
    rel.contains("/mock/")
        || rel.contains("/__tests__/")
        || rel.ends_with(".test.ts")
        || rel.ends_with(".test.tsx")
        || rel.ends_with(".spec.ts")
        || rel.ends_with(".spec.tsx")
        || rel.ends_with(".d.ts")
        || rel.ends_with(".stories.ts")
        || rel.ends_with(".stories.tsx")
}

pub fn collect_web_repo_calls(repo_root: &Path) -> Result<Vec<ClientHttpCall>, String> {
    let files = collect_repo_sources(
        repo_root,
        &["app/apps/web/src"],
        &["ts", "tsx"],
        is_skipped_web_path,
    )?;
    let mut calls = Vec::new();
    for (rel, src) in files {
        calls.extend(extract_web_calls(&src, &rel)?);
    }
    Ok(dedup_calls(calls))
}

pub(crate) fn collect_repo_sources(
    repo_root: &Path,
    roots: &[&str],
    exts: &[&str],
    skip: fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    for rel_root in roots {
        let dir = repo_root.join(rel_root);
        let meta = fs::symlink_metadata(&dir)
            .map_err(|err| format!("missing scan root {rel_root}: {err}"))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("scan root {rel_root} is not a real directory"));
        }
        let mut paths = Vec::new();
        collect_files_with_ext(&dir, exts, &mut paths)?;
        for abs in paths {
            let rel = repo_relative(repo_root, &abs);
            if !skip(&rel) {
                let text = fs::read_to_string(&abs)
                    .map_err(|err| format!("failed to read {rel}: {err}"))?;
                files.insert(rel, text);
            }
        }
    }
    Ok(files)
}

pub fn collect_all_repo_calls(repo_root: &Path) -> Result<Vec<ClientHttpCall>, String> {
    let mut calls = collect_rust_repo_calls(repo_root)?;
    calls.extend(collect_web_repo_calls(repo_root)?);
    Ok(dedup_calls(calls))
}

fn repo_relative(repo_root: &Path, abs: &Path) -> String {
    abs.strip_prefix(repo_root)
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/")
}

fn collect_files_with_ext(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) -> Result<(), String> {
    let dir_meta = fs::symlink_metadata(dir)
        .map_err(|err| format!("failed to stat {}: {err}", dir.display()))?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Ok(());
    }
    let entries =
        fs::read_dir(dir).map_err(|err| format!("failed to list {}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("dir entry error in {}: {err}", dir.display()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|err| format!("failed to stat {}: {err}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files_with_ext(&path, exts, out)?;
        } else if meta.is_file()
            && let Some(ext) = path.extension().and_then(|s| s.to_str())
            && exts.contains(&ext)
        {
            out.push(path);
        }
    }
    Ok(())
}

fn dedup_calls(calls: Vec<ClientHttpCall>) -> Vec<ClientHttpCall> {
    let mut seen: BTreeMap<(String, String, String), ClientHttpCall> = BTreeMap::new();
    for call in calls {
        let key = (call.client.clone(), call.method.clone(), call.path.clone());
        seen.entry(key)
            .and_modify(|existing| {
                if (&call.source_file, call.line) < (&existing.source_file, existing.line) {
                    *existing = call.clone();
                }
            })
            .or_insert(call);
    }
    seen.into_values().collect()
}

pub fn normalize_api_path(raw: &str) -> Option<String> {
    let clean = strip_query_and_fragment(raw.trim()).trim();
    if clean.is_empty() {
        return None;
    }
    let without_scheme = if let Some(idx) = clean.find("/api/") {
        &clean[idx..]
    } else if clean == "/api" || clean == "api" {
        "/api"
    } else if clean.starts_with("api/") {
        return normalize_slash_path(&format!("/{clean}"));
    } else {
        return None;
    };
    normalize_slash_path(without_scheme)
}

fn strip_query_and_fragment(s: &str) -> &str {
    let mut end = s.len();
    for ch in ['?', '#'] {
        if let Some(idx) = s.find(ch) {
            end = end.min(idx);
        }
    }
    &s[..end]
}

fn normalize_slash_path(raw: &str) -> Option<String> {
    let before_query = strip_query_and_fragment(raw).trim();
    if !before_query.starts_with("/api") {
        return None;
    }
    let replaced = replace_braced_placeholders(before_query);
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() {
            continue;
        }
        parts.push(seg);
    }
    if parts.is_empty() || parts[0] != "api" {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

fn replace_braced_placeholders(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
            i += 2;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '{' {
                    depth += 1;
                } else if chars[i] == '}' {
                    depth -= 1;
                }
                i += 1;
            }
            out.push_str("{param}");
        } else if chars[i] == '{' {
            i += 1;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '{' {
                    depth += 1;
                } else if chars[i] == '}' {
                    depth -= 1;
                }
                i += 1;
            }
            out.push_str("{param}");
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}
