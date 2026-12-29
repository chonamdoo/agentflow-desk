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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub use cap_guards::{
    CapabilityGuardAudit, CapabilityGuardBinding, ClientGuardInventory, EntryPointCall,
    EntryPointGuardReport, GuardViolationReason, UnavailableUiBehavior,
    analyze_sources_guard_inventory, capability_enum_variant, collect_repo_guard_inventory,
    verify_unavailable_ui_guards,
};
pub use rust_extract::extract_rust_calls;
pub use web_extract::extract_web_calls;

pub(crate) fn map_parallel_bounded<T, R, E>(
    items: &[T],
    f: &(dyn Fn(&T) -> Result<R, E> + Sync),
) -> Result<Vec<R>, E>
where
    T: Sync,
    R: Send,
    E: Send,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 4)
        .min(items.len());
    if workers == 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let (mut results, mut errors) = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut local_ok = Vec::new();
                    let mut local_err = None;
                    loop {
                        if failed.load(Ordering::Relaxed) {
                            break;
                        }
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        if idx >= items.len() {
                            break;
                        }
                        match f(&items[idx]) {
                            Ok(val) => local_ok.push((idx, val)),
                            Err(err) => {
                                failed.store(true, Ordering::Relaxed);
                                local_err = Some((idx, err));
                                break;
                            }
                        }
                    }
                    (local_ok, local_err)
                })
            })
            .collect();
        let mut merged_ok: Vec<(usize, R)> = Vec::with_capacity(items.len());
        let mut merged_err: Vec<(usize, E)> = Vec::new();
        for handle in handles {
            let (chunk_ok, chunk_err) = handle
                .join()
                .unwrap_or_else(|_| panic!("parallel analysis worker panicked"));
            merged_ok.extend(chunk_ok);
            if let Some(err) = chunk_err {
                merged_err.push(err);
            }
        }
        (merged_ok, merged_err)
    });
    if !errors.is_empty() {
        errors.sort_by_key(|(idx, _)| *idx);
        return Err(errors.remove(0).1);
    }
    results.sort_by_key(|(idx, _)| *idx);
    Ok(results.into_iter().map(|(_, val)| val).collect())
}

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
    let entries = collect_repo_paths(repo_root, &root_refs, &["rs"], is_skipped_rust_path)?;
    let per_file = map_parallel_bounded(&entries, &|(rel, abs)| {
        let src = fs::read_to_string(abs).map_err(|err| format!("failed to read {rel}: {err}"))?;
        extract_rust_calls(&src, rel)
    })?;
    let mut calls = Vec::new();
    for file_calls in per_file {
        calls.extend(file_calls);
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
    let entries = collect_repo_paths(
        repo_root,
        &["app/apps/web/src"],
        &["ts", "tsx"],
        is_skipped_web_path,
    )?;
    let per_file = map_parallel_bounded(&entries, &|(rel, abs)| {
        let src = fs::read_to_string(abs).map_err(|err| format!("failed to read {rel}: {err}"))?;
        extract_web_calls(&src, rel)
    })?;
    let mut calls = Vec::new();
    for file_calls in per_file {
        calls.extend(file_calls);
    }
    Ok(dedup_calls(calls))
}

pub(crate) fn collect_repo_paths(
    repo_root: &Path,
    roots: &[&str],
    exts: &[&str],
    skip: fn(&str) -> bool,
) -> Result<Vec<(String, PathBuf)>, String> {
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
                files.insert(rel, abs);
            }
        }
    }
    Ok(files.into_iter().collect())
}

pub(crate) fn collect_repo_sources(
    repo_root: &Path,
    roots: &[&str],
    exts: &[&str],
    skip: fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, String> {
    let entries = collect_repo_paths(repo_root, roots, exts, skip)?;
    let read = map_parallel_bounded(&entries, &|(rel, abs)| {
        let text = fs::read_to_string(abs).map_err(|err| format!("failed to read {rel}: {err}"))?;
        Ok::<_, String>((rel.clone(), text))
    })?;
    Ok(read.into_iter().collect())
}

pub fn collect_all_repo_calls(repo_root: &Path) -> Result<Vec<ClientHttpCall>, String> {
    let mut calls = collect_rust_repo_calls(repo_root)?;
    calls.extend(collect_web_repo_calls(repo_root)?);
    Ok(dedup_calls(calls))
}

pub fn collect_repo_calls_and_guard_inventory(
    repo_root: &Path,
) -> Result<(Vec<ClientHttpCall>, ClientGuardInventory), String> {
    let rust_roots = collect_gpui_src_roots(repo_root)?;
    let rust_root_refs: Vec<&str> = rust_roots.iter().map(String::as_str).collect();
    let rust_entries =
        collect_repo_paths(repo_root, &rust_root_refs, &["rs"], is_skipped_rust_path)?;
    let web_entries = collect_repo_paths(
        repo_root,
        &["app/apps/web/src"],
        &["ts", "tsx"],
        is_skipped_web_path,
    )?;

    let rust_parts = map_parallel_bounded(&rust_entries, &|(rel, abs)| {
        let src = fs::read_to_string(abs).map_err(|err| format!("failed to read {rel}: {err}"))?;
        let ast = syn::parse_file(&src)
            .map_err(|err| format!("failed to parse rust file {rel}: {err}"))?;
        let consts = rust_extract::collect_rust_consts(&ast.items);
        let calls = rust_extract::extract_rust_calls_from_ast(&ast, &consts, rel);
        let (rust_fns, rust_terminals) = cap_guards::analyze_rust_ast_local(&ast, &consts, rel);
        Ok::<_, String>((calls, rust_fns, rust_terminals))
    })?;

    let web_parts = map_parallel_bounded(&web_entries, &|(rel, abs)| {
        let src = fs::read_to_string(abs).map_err(|err| format!("failed to read {rel}: {err}"))?;
        let extracted = web_extract::extract_web_calls_with_offsets(&src, rel)?;
        Ok::<_, String>((rel.clone(), src, extracted))
    })?;

    let mut calls = Vec::new();
    let mut inv = ClientGuardInventory::default();
    for (file_calls, rust_fns, rust_terminals) in rust_parts {
        calls.extend(file_calls);
        cap_guards::merge_rust_guard_part(&mut inv, rust_fns, rust_terminals);
    }

    let mut web_files = BTreeMap::new();
    let mut web_parsed = BTreeMap::new();
    for (rel, src, extracted) in web_parts {
        calls.extend(extracted.calls.iter().map(|(call, _)| call.clone()));
        web_files.insert(rel.clone(), src);
        web_parsed.insert(rel, extracted);
    }
    web_cap_guards::analyze_extracted_web_sources(&web_files, web_parsed, &mut inv.web_fns)?;

    Ok((dedup_calls(calls), inv))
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
    let without_scheme = if clean == "/api" || clean == "api" {
        "/api"
    } else if clean.starts_with("api/") {
        return normalize_slash_path(&format!("/{clean}"));
    } else if clean.starts_with("/api/") {
        return normalize_slash_path(clean);
    } else if let Some(idx) = clean.find("/api/") {
        &clean[idx..]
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
