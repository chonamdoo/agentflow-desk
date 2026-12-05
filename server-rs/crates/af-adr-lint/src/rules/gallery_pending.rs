use crate::Violation;
use crate::diff::{FileDiff, FileStatus};

pub const GALLERY_PENDING_RULE: &str = "gallery-pending-shrink-only";
pub const GALLERY_PENDING_LIST: &str =
    "experiments/desk-gpui/crates/desk-gpui/src/gallery/unregistered-sources.txt";
pub const GALLERY_PENDING_BOOTSTRAP_LINES: usize = 49;

pub fn is_gallery_pending_list(path: &str) -> bool {
    path == GALLERY_PENDING_LIST
}

pub fn check_gallery_pending_list(file_diff: &FileDiff, violations: &mut Vec<Violation>) {
    let Some(path) = file_diff.new_path.as_deref() else {
        return;
    };
    if !is_gallery_pending_list(path) {
        return;
    }
    let added = file_diff.added_lines();
    if file_diff.status == FileStatus::Added {
        if let Some((line, _)) = added.get(GALLERY_PENDING_BOOTSTRAP_LINES) {
            violations.push(Violation {
                rule: GALLERY_PENDING_RULE,
                path: path.to_string(),
                line: *line,
                message: format!(
                    "the gallery pending list may be created with at most {GALLERY_PENDING_BOOTSTRAP_LINES} lines; register the screen in a gallery fixture `sources` instead"
                ),
            });
        }
        return;
    }
    for (line, text) in added {
        violations.push(Violation {
            rule: GALLERY_PENDING_RULE,
            path: path.to_string(),
            line,
            message: format!(
                "added line `{text}` grows the gallery pending list; it may only shrink, so register the file in a gallery fixture `sources` instead (ADR-0026)"
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{GALLERY_PENDING_BOOTSTRAP_LINES, GALLERY_PENDING_LIST, GALLERY_PENDING_RULE};
    use crate::lint_diff_text;

    fn rule_hits(diff: &str) -> Vec<usize> {
        lint_diff_text(diff, false)
            .into_iter()
            .filter(|v| v.rule == GALLERY_PENDING_RULE)
            .map(|v| v.line)
            .collect()
    }

    fn modified_diff(body: &str) -> String {
        format!(
            "diff --git a/{GALLERY_PENDING_LIST} b/{GALLERY_PENDING_LIST}\nindex 1111111..2222222 100644\n--- a/{GALLERY_PENDING_LIST}\n+++ b/{GALLERY_PENDING_LIST}\n{body}"
        )
    }

    fn created_diff(lines: usize) -> String {
        let mut diff = format!(
            "diff --git a/{GALLERY_PENDING_LIST} b/{GALLERY_PENDING_LIST}\nnew file mode 100644\n--- /dev/null\n+++ b/{GALLERY_PENDING_LIST}\n@@ -0,0 +1,{lines} @@\n"
        );
        for index in 0..lines {
            diff.push_str(&format!("+pane_{index}.rs\n"));
        }
        diff
    }

    #[test]
    fn appending_a_pending_source_is_a_violation() {
        let diff = modified_diff("@@ -1,2 +1,3 @@\n a.rs\n b.rs\n+c.rs\n");
        assert_eq!(rule_hits(&diff), vec![3]);
    }

    #[test]
    fn replacing_a_pending_source_is_a_violation() {
        let diff = modified_diff("@@ -1,2 +1,2 @@\n a.rs\n-b.rs\n+z.rs\n");
        assert_eq!(rule_hits(&diff), vec![2]);
    }

    #[test]
    fn removing_pending_sources_is_allowed() {
        let diff = modified_diff("@@ -1,3 +1,1 @@\n a.rs\n-b.rs\n-c.rs\n");
        assert!(rule_hits(&diff).is_empty());
    }

    #[test]
    fn creating_the_list_is_capped_at_the_bootstrap_size() {
        assert!(rule_hits(&created_diff(GALLERY_PENDING_BOOTSTRAP_LINES)).is_empty());
        assert_eq!(
            rule_hits(&created_diff(GALLERY_PENDING_BOOTSTRAP_LINES + 1)),
            vec![GALLERY_PENDING_BOOTSTRAP_LINES + 1]
        );
    }

    #[test]
    fn other_text_files_are_not_checked() {
        let diff = "diff --git a/docs/notes.txt b/docs/notes.txt\nindex 1111111..2222222 100644\n--- a/docs/notes.txt\n+++ b/docs/notes.txt\n@@ -1,1 +1,2 @@\n a\n+b\n";
        assert!(rule_hits(diff).is_empty());
    }
}
