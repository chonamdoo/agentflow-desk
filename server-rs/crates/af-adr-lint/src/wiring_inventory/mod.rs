pub mod rust_extract;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use rust_extract::extract_rust_calls;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClientHttpCall {
    pub client: String,
    pub method: String,
    pub path: String,
    pub source_file: String,
    pub line: usize,
}

pub fn collect_rust_repo_calls(repo_root: &Path) -> Result<Vec<ClientHttpCall>, String> {
    let mut calls = Vec::new();
    let mut rust_files = Vec::new();
    collect_files_with_ext(
        &repo_root.join("experiments/desk-gpui/crates/desk-protocol/src"),
        &["rs"],
        &mut rust_files,
    )?;
    collect_files_with_ext(
        &repo_root.join("experiments/desk-gpui/crates/desk-gpui/src"),
        &["rs"],
        &mut rust_files,
    )?;
    rust_files.sort();
    for abs_path in rust_files {
        let rel = repo_relative(repo_root, &abs_path);
        if is_skipped_rust_path(&rel) {
            continue;
        }
        let src =
            fs::read_to_string(&abs_path).map_err(|err| format!("failed to read {rel}: {err}"))?;
        let extracted = extract_rust_calls(&src, &rel)?;
        calls.extend(extracted);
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

fn repo_relative(repo_root: &Path, abs: &Path) -> String {
    abs.strip_prefix(repo_root)
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/")
}

fn collect_files_with_ext(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let entries =
        fs::read_dir(dir).map_err(|err| format!("failed to list {}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("dir entry error in {}: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_with_ext(&path, exts, out)?;
        } else if let Some(ext) = path.extension().and_then(|s| s.to_str())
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
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = if let Some(idx) = trimmed.find("/api/") {
        &trimmed[idx..]
    } else if trimmed == "/api" || trimmed == "api" {
        "/api"
    } else if trimmed.starts_with("api/") {
        return normalize_slash_path(&format!("/{trimmed}"));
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
