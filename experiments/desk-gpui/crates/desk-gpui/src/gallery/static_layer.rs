use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::registry::all_entries;

const PENDING_SOURCES: &str = include_str!("unregistered-sources.txt");
const GALLERY_DIR: &str = "gallery/";
const HOST_CRATE_NAME: &str = "desk-gpui";
const PROTOCOL_CRATE_NAME: &str = "desk-protocol";
const RENDER_MARKERS: [&str; 4] = ["fn render", " Render for ", " RenderOnce for ", "div()"];

pub fn check() -> i32 {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (scanned_files, sibling_crates) = match scan_workspace_render_files(manifest_dir) {
        Ok(result) => result,
        Err((path, err)) => {
            eprintln!("gallery static: FAIL cannot scan {}: {err}", path.display());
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
    let mut violations = violations(&scanned_files, &registered, &pending, &sibling_crates);
    violations.extend(check_protected_design_guards(manifest_dir));
    for violation in &violations {
        eprintln!("FAIL {violation}");
    }
    println!(
        "gallery static: render_files={} registered={} pending={} violations={}",
        scanned_files.len(),
        registered.len(),
        pending.len(),
        violations.len()
    );
    i32::from(!violations.is_empty())
}

fn scan_workspace_render_files(
    manifest_dir: &Path,
) -> Result<(BTreeSet<String>, BTreeSet<String>), (PathBuf, std::io::Error)> {
    let src_root = manifest_dir.join("src");
    let mut scanned_files = render_files(&src_root, "").map_err(|err| (src_root, err))?;
    let mut sibling_crates = BTreeSet::new();
    let Some(crates_dir) = manifest_dir.parent() else {
        return Ok((scanned_files, sibling_crates));
    };
    let entries = fs::read_dir(crates_dir).map_err(|err| (crates_dir.to_path_buf(), err))?;
    let mut sibling_dirs: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| (crates_dir.to_path_buf(), err))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(crate_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if matches!(crate_name, HOST_CRATE_NAME | PROTOCOL_CRATE_NAME) {
            continue;
        }
        let sibling_src = path.join("src");
        if sibling_src.is_dir() {
            sibling_dirs.push((crate_name.to_string(), sibling_src));
        }
    }
    sibling_dirs.sort_by(|a, b| a.0.cmp(&b.0));
    for (crate_name, sibling_src) in sibling_dirs {
        let prefix = format!("{crate_name}/src/");
        let found = render_files(&sibling_src, &prefix).map_err(|err| (sibling_src, err))?;
        scanned_files.extend(found);
        sibling_crates.insert(crate_name);
    }
    Ok((scanned_files, sibling_crates))
}

fn source_label(file: &str, sibling_crates: &BTreeSet<String>) -> String {
    if let Some((crate_name, _)) = file.split_once("/src/")
        && sibling_crates.contains(crate_name)
    {
        return file.to_string();
    }
    format!("src/{file}")
}

fn violations(
    scanned_files: &BTreeSet<String>,
    registered: &BTreeSet<&str>,
    pending: &[&str],
    sibling_crates: &BTreeSet<String>,
) -> Vec<String> {
    let mut found = Vec::new();
    let pending_set: BTreeSet<&str> = pending.iter().copied().collect();
    if pending_set.len() != pending.len() {
        found.push("static-duplicate unregistered-sources.txt lists a file twice".to_string());
    }
    for file in scanned_files {
        let file = file.as_str();
        if !registered.contains(file) && !pending_set.contains(file) {
            let label = source_label(file, sibling_crates);
            found.push(format!(
                "static-unregistered {label} renders UI but no gallery entry lists it in `sources`"
            ));
        }
    }
    for source in registered {
        let label = source_label(source, sibling_crates);
        if !scanned_files.contains(*source) {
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
        if !scanned_files.contains(*source) {
            let label = source_label(source, sibling_crates);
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

fn production_code_slice(source: &str) -> &str {
    source
        .split("\n#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or(source)
}

pub fn check_protected_design_guards(manifest_dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let Some(crates_dir) = manifest_dir.parent() else {
        return found;
    };

    let closed_slots_path = crates_dir.join("desk-ui-kit/src/nara/closed_slots.rs");
    if let Ok(text) = fs::read_to_string(&closed_slots_path) {
        let code_body = production_code_slice(&text);
        for forbidden in ["AnyElement", "IntoElement", ".border_1()"] {
            if code_body.contains(forbidden) {
                found.push(format!(
                    "design-guard desk-ui-kit/src/nara/closed_slots.rs must not contain {forbidden}"
                ));
            }
        }
    } else {
        found.push("design-guard missing desk-ui-kit/src/nara/closed_slots.rs".to_string());
    }

    let raw_warning_forbidden = [
        "desk-gpui/src/inbox_pane.rs",
        "desk-gpui/src/session_question_card.rs",
        "desk-ui-kit/src/nara/question_dock.rs",
    ];
    for rel in raw_warning_forbidden {
        if let Ok(text) = fs::read_to_string(crates_dir.join(rel)) {
            let code_body = production_code_slice(&text);
            if code_body.contains("amber_rimmed_card")
                && !code_body.contains("render_approval_warning")
            {
                found.push(format!(
                    "design-guard {rel} bypasses render_approval_warning with raw warning card"
                ));
            }
        }
    }

    let hairline_protected = [
        ("desk-gpui/src/inbox_pane.rs", "render_approval_warning"),
        (
            "desk-gpui/src/session_question_card.rs",
            "render_approval_warning",
        ),
        ("desk-gpui/src/pm_work_tasks.rs", "render_pm_task_row"),
        (
            "desk-gpui/src/overview_rail.rs",
            "render_thread_schedule_row",
        ),
        (
            "desk-gpui/src/failover_toast.rs",
            "render_attention_toast_slot",
        ),
        (
            "desk-ui-kit/src/nara/question_dock.rs",
            "render_approval_warning",
        ),
        ("desk-gpui/src/provider_cli_update_view.rs", ""),
        ("desk-gpui/src/bot_workflows_view.rs", ""),
    ];
    for (rel, required_slot) in hairline_protected {
        let path = crates_dir.join(rel);
        let Ok(text) = fs::read_to_string(&path) else {
            found.push(format!("design-guard missing {rel}"));
            continue;
        };
        let code_body = production_code_slice(&text);
        if code_body.contains(".border_1()") {
            found.push(format!(
                "design-guard {rel} uses numeric .border_1() instead of border::HAIRLINE"
            ));
        }
        if !required_slot.is_empty() && !code_body.contains(required_slot) {
            found.push(format!(
                "design-guard {rel} must render through closed slot {required_slot}"
            ));
        }
    }

    if let Ok(main_text) = fs::read_to_string(crates_dir.join("desk-gpui/src/main.rs"))
        && !production_code_slice(&main_text).contains("render_confirm_danger_dialog")
    {
        found.push(
            "design-guard desk-gpui/src/main.rs must render danger confirm dialog via render_confirm_danger_dialog"
                .to_string(),
        );
    }

    if let Ok(rail_text) = fs::read_to_string(crates_dir.join("desk-gpui/src/overview_rail.rs")) {
        let code_body = production_code_slice(&rail_text);
        if code_body.contains("실행 중인 에이전트") {
            found.push(
                "design-guard desk-gpui/src/overview_rail.rs must use 작업 중인 에이전트"
                    .to_string(),
            );
        }
        if code_body.contains("대화 고정") {
            found.push(
                "design-guard desk-gpui/src/overview_rail.rs must not render 대화 고정".to_string(),
            );
        }
        if code_body.contains(".py(px(space::S1_5U))") {
            found.push(
                "design-guard desk-gpui/src/overview_rail.rs must keep list padding >= S2U"
                    .to_string(),
            );
        }
    }

    if let Ok(wf_text) = fs::read_to_string(crates_dir.join("desk-protocol/src/workflows.rs")) {
        let code_body = production_code_slice(&wf_text);
        if code_body.contains("\"jq\"") {
            found.push(
                "design-guard desk-protocol/src/workflows.rs must use links.check default instead of jq"
                    .to_string(),
            );
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{has_render_code, scan_workspace_render_files, source_label, violations};

    fn files(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "af-gallery-static-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.0.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(path, content).expect("write file");
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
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
        let siblings = BTreeSet::new();
        assert!(violations(&render, &registered, &["b.rs"], &siblings).is_empty());
    }

    #[test]
    fn unlisted_render_file_is_a_violation() {
        let render = files(&["a.rs", "new.rs"]);
        let registered: BTreeSet<&str> = ["a.rs"].into_iter().collect();
        let siblings = BTreeSet::new();
        let found = violations(&render, &registered, &[], &siblings);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("static-unregistered src/new.rs"));
    }

    #[test]
    fn stale_duplicate_and_still_pending_entries_are_violations() {
        let render = files(&["a.rs", "b.rs"]);
        let registered: BTreeSet<&str> = ["a.rs", "gone.rs"].into_iter().collect();
        let siblings = BTreeSet::new();
        let found = violations(
            &render,
            &registered,
            &["a.rs", "b.rs", "b.rs", "old.rs"],
            &siblings,
        );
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

    #[test]
    fn sibling_crates_are_scanned_and_protocol_is_ignored() {
        let ws = TempWorkspace::new("siblings");
        ws.write("desk-gpui/src/a.rs", "pub fn render_a() {}\n");
        ws.write("desk-gpui/src/gallery/demo.rs", "pub fn render_demo() {}\n");
        ws.write(
            "desk-gpui/src/foo/src/nested.rs",
            "pub fn render_nested() {}\n",
        );
        ws.write("desk-pane-chat/src/view.rs", "pub fn render_chat() {}\n");
        ws.write(
            "desk-pane-chat/src/gallery/widget.rs",
            "pub fn render_widget() {}\n",
        );
        ws.write("desk-protocol/src/lib.rs", "pub fn render_proto() {}\n");

        let (scanned, siblings) =
            scan_workspace_render_files(&ws.0.join("desk-gpui")).expect("scan");
        assert!(scanned.contains("a.rs"));
        assert!(scanned.contains("foo/src/nested.rs"));
        assert!(scanned.contains("desk-pane-chat/src/view.rs"));
        assert!(scanned.contains("desk-pane-chat/src/gallery/widget.rs"));
        assert!(!scanned.contains("gallery/demo.rs"));
        assert!(!scanned.contains("desk-protocol/src/lib.rs"));
        assert_eq!(siblings, files(&["desk-pane-chat"]));
        assert_eq!(
            source_label("foo/src/nested.rs", &siblings),
            "src/foo/src/nested.rs"
        );
        assert_eq!(
            source_label("desk-pane-chat/src/view.rs", &siblings),
            "desk-pane-chat/src/view.rs"
        );

        let registered: BTreeSet<&str> = ["a.rs", "foo/src/nested.rs"].into_iter().collect();
        let found = violations(&scanned, &registered, &[], &siblings);
        assert!(
            found
                .iter()
                .any(|v| v.starts_with("static-unregistered desk-pane-chat/src/view.rs"))
        );
        assert!(found.iter().any(|v| {
            v.starts_with("static-unregistered desk-pane-chat/src/gallery/widget.rs")
        }));
        assert!(!found.iter().any(|v| v.contains("desk-protocol")));
        let real_guards =
            super::check_protected_design_guards(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(
            real_guards.is_empty(),
            "protected design guards failed: {real_guards:?}"
        );
    }
}
