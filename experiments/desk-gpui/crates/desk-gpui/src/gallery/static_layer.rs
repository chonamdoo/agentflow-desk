use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::registry::all_entries;

const PENDING_SOURCES: &str = include_str!("unregistered-sources.txt");
const GALLERY_DIR: &str = "gallery/";

pub fn check() -> i32 {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let render_files = match render_files(&src_root) {
        Ok(files) => files,
        Err(err) => {
            eprintln!("gallery static: FAIL cannot scan {}: {err}", src_root.display());
            return 1;
        }
    };
    let registered: BTreeSet<&str> = all_entries()
        .flat_map(|entry| entry.sources.iter().copied())
        .collect();
    let pending: Vec<&str> = PENDING_SOURCES
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let violations = violations(&render_files, &registered, &pending);
    for violation in &violations {
        eprintln!("FAIL {violation}");
    }
    println!(
        "gallery static: render_files={} registered={} pending={} violations={}",
        render_files.len(),
        registered.len(),
        pending.len(),
        violations.len()
    );
    i32::from(!violations.is_empty())
}

fn violations(
    render_files: &BTreeSet<String>,
    registered: &BTreeSet<&str>,
    pending: &[&str],
) -> Vec<String> {
    let mut found = Vec::new();
    let pending_set: BTreeSet<&str> = pending.iter().copied().collect();
    if pending_set.len() != pending.len() {
        found.push("static-duplicate unregistered-sources.txt lists a file twice".to_string());
    }
    for file in render_files {
        let file = file.as_str();
        if !registered.contains(file) && !pending_set.contains(file) {
            found.push(format!(
                "static-unregistered src/{file} renders UI but no gallery entry lists it in `sources`"
            ));
        }
    }
    for source in registered {
        if !render_files.contains(*source) {
            found.push(format!(
                "static-stale-source src/{source} is in `sources` but has no render code"
            ));
        }
        if pending_set.contains(source) {
            found.push(format!(
                "static-still-pending src/{source} is registered; remove it from unregistered-sources.txt"
            ));
        }
    }
    for source in &pending_set {
        if !render_files.contains(*source) {
            found.push(format!(
                "static-stale-pending src/{source} is listed in unregistered-sources.txt but has no render code"
            ));
        }
    }
    found
}

fn render_files(src_root: &Path) -> std::io::Result<BTreeSet<String>> {
    let mut files = BTreeSet::new();
    let mut stack: Vec<PathBuf> = vec![src_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let Ok(relative) = path.strip_prefix(src_root) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if relative.starts_with(GALLERY_DIR) {
                continue;
            }
            if has_render_code(&fs::read_to_string(&path)?) {
                files.insert(relative);
            }
        }
    }
    Ok(files)
}

fn has_render_code(source: &str) -> bool {
    source.lines().any(|line| {
        line.contains("fn render") || (line.contains("impl") && line.contains(" Render for "))
    })
}
