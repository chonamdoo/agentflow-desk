use crate::Violation;
use crate::diff::{FileDiff, FileStatus};

pub const GALLERY_PENDING_RULE: &str = "gallery-pending-shrink-only";
pub const GALLERY_PENDING_LIST: &str =
    "experiments/desk-gpui/crates/desk-gpui/src/gallery/unregistered-sources.txt";
pub const GALLERY_REGISTRY: &str = "experiments/desk-gpui/crates/desk-gpui/src/gallery/registry.rs";
pub const GALLERY_PENDING_BOOTSTRAP_LINES: usize = 49;

fn touches_pending_list(file_diff: &FileDiff) -> bool {
    [&file_diff.old_path, &file_diff.new_path]
        .into_iter()
        .any(|path| path.as_deref() == Some(GALLERY_PENDING_LIST))
}

fn introduces_gallery(file_diffs: &[FileDiff]) -> bool {
    file_diffs.iter().any(|file_diff| {
        file_diff.status == FileStatus::Added
            && file_diff.new_path.as_deref() == Some(GALLERY_REGISTRY)
    })
}

fn violation(line: usize, message: String) -> Violation {
    Violation {
        rule: GALLERY_PENDING_RULE,
        path: GALLERY_PENDING_LIST.to_string(),
        line,
        message,
    }
}

pub fn check_gallery_pending_list(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = introduces_gallery(file_diffs);
    for file_diff in file_diffs.iter().filter(|diff| touches_pending_list(diff)) {
        if file_diff.is_binary {
            violations.push(violation(
                1,
                "the gallery pending list changed as a binary diff; it must stay a reviewable text file that only shrinks (ADR-0026)".to_string(),
            ));
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(violation(
                1,
                "the gallery pending list may not be deleted; remove only the lines of files you register (ADR-0026)".to_string(),
            )),
            FileStatus::Renamed => violations.push(violation(
                1,
                "the gallery pending list may not be renamed or replaced by a rename (ADR-0026)".to_string(),
            )),
            FileStatus::Added if !bootstrap => violations.push(violation(
                1,
                format!(
                    "the gallery pending list may be created only together with {GALLERY_REGISTRY}; recreating it later would let it grow (ADR-0026)"
                ),
            )),
            FileStatus::Added => {
                if let Some((line, _)) = file_diff.added_lines().get(GALLERY_PENDING_BOOTSTRAP_LINES) {
                    violations.push(violation(
                        *line,
                        format!(
                            "the gallery pending list may be created with at most {GALLERY_PENDING_BOOTSTRAP_LINES} lines; register the screen in a gallery fixture `sources` instead"
                        ),
                    ));
                }
            }
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    violations.push(violation(
                        line,
                        format!(
                            "added line `{text}` grows the gallery pending list; it may only shrink, so register the file in a gallery fixture `sources` instead (ADR-0026)"
                        ),
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GALLERY_PENDING_BOOTSTRAP_LINES, GALLERY_PENDING_LIST, GALLERY_PENDING_RULE,
        GALLERY_REGISTRY,
    };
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

    fn created_diff(path: &str, lines: usize) -> String {
        let mut diff = format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n"
        );
        for index in 0..lines {
            diff.push_str(&format!("+pane_{index}.rs\n"));
        }
        diff
    }

    fn with_registry(diff: String) -> String {
        created_diff(GALLERY_REGISTRY, 1) + &diff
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
    fn creating_the_list_with_the_gallery_is_capped_at_the_bootstrap_size() {
        let at_cap = with_registry(created_diff(
            GALLERY_PENDING_LIST,
            GALLERY_PENDING_BOOTSTRAP_LINES,
        ));
        assert!(rule_hits(&at_cap).is_empty());
        let over_cap = with_registry(created_diff(
            GALLERY_PENDING_LIST,
            GALLERY_PENDING_BOOTSTRAP_LINES + 1,
        ));
        assert_eq!(
            rule_hits(&over_cap),
            vec![GALLERY_PENDING_BOOTSTRAP_LINES + 1]
        );
    }

    #[test]
    fn recreating_the_list_after_the_gallery_exists_is_a_violation() {
        assert_eq!(rule_hits(&created_diff(GALLERY_PENDING_LIST, 1)), vec![1]);
    }

    #[test]
    fn deleting_the_list_is_a_violation() {
        let diff = format!(
            "diff --git a/{GALLERY_PENDING_LIST} b/{GALLERY_PENDING_LIST}\ndeleted file mode 100644\n--- a/{GALLERY_PENDING_LIST}\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a.rs\n-b.rs\n"
        );
        assert_eq!(rule_hits(&diff), vec![1]);
    }

    #[test]
    fn renaming_onto_or_away_from_the_list_is_a_violation() {
        let onto = format!(
            "diff --git a/other.txt b/{GALLERY_PENDING_LIST}\nsimilarity index 100%\nrename from other.txt\nrename to {GALLERY_PENDING_LIST}\n"
        );
        assert_eq!(rule_hits(&onto), vec![1]);
        let away = format!(
            "diff --git a/{GALLERY_PENDING_LIST} b/other.txt\nsimilarity index 100%\nrename from {GALLERY_PENDING_LIST}\nrename to other.txt\n"
        );
        assert_eq!(rule_hits(&away), vec![1]);
    }

    #[test]
    fn binary_diff_of_the_list_is_a_violation() {
        let diff = format!(
            "diff --git a/{GALLERY_PENDING_LIST} b/{GALLERY_PENDING_LIST}\nindex 1111111..2222222 100644\nBinary files a/{GALLERY_PENDING_LIST} and b/{GALLERY_PENDING_LIST} differ\n"
        );
        assert_eq!(rule_hits(&diff), vec![1]);
    }

    #[test]
    fn other_text_files_are_not_checked() {
        let diff = "diff --git a/docs/notes.txt b/docs/notes.txt\nindex 1111111..2222222 100644\n--- a/docs/notes.txt\n+++ b/docs/notes.txt\n@@ -1,1 +1,2 @@\n a\n+b\n";
        assert!(rule_hits(diff).is_empty());
    }
}
