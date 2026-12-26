use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::registry::all_entries;

const PENDING_SOURCES: &str = include_str!("unregistered-sources.txt");
const GALLERY_DIR: &str = "gallery/";
const SIBLING_UI_CRATES: [&str; 4] = [
    "desk-ui-kit",
    "desk-pane-chat",
    "desk-pane-bots",
    "desk-pane-ops",
];
const RENDER_MARKERS: [&str; 4] = ["fn render", " Render for ", " RenderOnce for ", "div()"];

pub fn check() -> i32 {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_root = manifest_dir.join("src");
    let mut render_files = match render_files(&src_root, "") {
        Ok(files) => files,
        Err(err) => {
            eprintln!(
                "gallery static: FAIL cannot scan {}: {err}",
                src_root.display()
            );
            return 1;
        }
    };
    if let Some(crates_dir) = manifest_dir.parent() {
        for crate_name in SIBLING_UI_CRATES {
            let sibling_src = crates_dir.join(crate_name).join("src");
            if !sibling_src.is_dir() {
                continue;
            }
            let prefix = format!("{crate_name}/src/");
            match render_files(&sibling_src, &prefix) {
                Ok(files) => render_files.extend(files),
                Err(err) => {
                    eprintln!(
                        "gallery static: FAIL cannot scan {}: {err}",
                        sibling_src.display()
                    );
                    return 1;
                }
            }
        }
    }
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

fn source_label(file: &str) -> String {
    if file.contains("/src/") {
        file.to_string()
    } else {
        format!("src/{file}")
    }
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
            let label = source_label(file);
            found.push(format!(
                "static-unregistered {label} renders UI but no gallery entry lists it in `sources`"
            ));
        }
    }
    for source in registered {
        let label = source_label(source);
        if !render_files.contains(*source) {
            found.push(format!(
                "static-stale-source {label} is in `sources` but has no render code"
            ));
        }
        if pending_set.contains(source) {
            found.push(format!(
                "static-still-pending {label} is registered; remove it from unregistered-sources.txt"
            ));
        }
    }
    for source in &pending_set {
        if !render_files.contains(*source) {
            let label = source_label(source);
            found.push(format!(
                "static-stale-pending {label} is listed in unregistered-sources.txt but has no render code"
            ));
        }
    }
    found
}

fn render_files(src_root: &Path, key_prefix: &str) -> std::io::Result<BTreeSet<String>> {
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
            if key_prefix.is_empty() && relative.starts_with(GALLERY_DIR) {
                continue;
            }
            if has_render_code(&fs::read_to_string(&path)?) {
                files.insert(format!("{key_prefix}{relative}"));
            }
        }
    }
    Ok(files)
}

fn has_render_code(source: &str) -> bool {
    let flat = source.split_whitespace().collect::<Vec<_>>().join(" ");
    RENDER_MARKERS.iter().any(|marker| flat.contains(marker))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{has_render_code, violations};

    fn files(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn render_code_markers_are_detected() {
        assert!(has_render_code("impl Render for Pane {}"));
        assert!(has_render_code("impl<T> Render for Pane<T> {}"));
        assert!(has_render_code("impl Render\n    for Pane {}"));
        assert!(has_render_code("impl RenderOnce for Chip {}"));
        assert!(has_render_code("pub fn render_row() {}"));
        assert!(has_render_code("pub fn progress() -> Div {\n    div()\n}"));
    }

    #[test]
    fn plain_code_is_not_render_code() {
        assert!(!has_render_code(
            "pub fn parse(input: &str) -> usize { input.len() }"
        ));
        assert!(!has_render_code("struct Renderer;"));
    }

    #[test]
    fn registered_and_pending_files_pass() {
        let render = files(&["a.rs", "b.rs"]);
        let registered: BTreeSet<&str> = ["a.rs"].into_iter().collect();
        assert!(violations(&render, &registered, &["b.rs"]).is_empty());
    }

    #[test]
    fn unlisted_render_file_is_a_violation() {
        let render = files(&["a.rs", "new.rs"]);
        let registered: BTreeSet<&str> = ["a.rs"].into_iter().collect();
        let found = violations(&render, &registered, &[]);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("static-unregistered src/new.rs"));
    }

    #[test]
    fn stale_duplicate_and_still_pending_entries_are_violations() {
        let render = files(&["a.rs", "b.rs"]);
        let registered: BTreeSet<&str> = ["a.rs", "gone.rs"].into_iter().collect();
        let found = violations(&render, &registered, &["a.rs", "b.rs", "b.rs", "old.rs"]);
        let kinds: Vec<&str> = found
            .iter()
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        assert_eq!(
            kinds,
            vec![
                "static-duplicate",
                "static-still-pending",
                "static-stale-source",
                "static-stale-pending",
            ]
        );
    }
}
