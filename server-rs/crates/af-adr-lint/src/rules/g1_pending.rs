use crate::Violation;
use crate::diff::{FileDiff, FileStatus};

pub const G1_PENDING_RULE: &str = "g1-pending-shrink-only";
pub const G1_PENDING_LIST: &str = "tools/g1-wiring-pending.txt";
pub const G1_GATE_TEST: &str = "server-rs/crates/af-desk-server/tests/g1_wiring_gate.rs";
pub const G1_PENDING_BOOTSTRAP_LINES: usize = 148;

fn touches_pending_list(file_diff: &FileDiff) -> bool {
    [&file_diff.old_path, &file_diff.new_path]
        .into_iter()
        .any(|path| path.as_deref() == Some(G1_PENDING_LIST))
}

fn introduces_g1_gate(file_diffs: &[FileDiff]) -> bool {
    file_diffs.iter().any(|file_diff| {
        file_diff.status == FileStatus::Added && file_diff.new_path.as_deref() == Some(G1_GATE_TEST)
    })
}

fn violation(line: usize, message: String) -> Violation {
    Violation {
        rule: G1_PENDING_RULE,
        path: G1_PENDING_LIST.to_string(),
        line,
        message,
    }
}

pub fn check_g1_pending_list(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = introduces_g1_gate(file_diffs);
    for file_diff in file_diffs.iter().filter(|diff| touches_pending_list(diff)) {
        if file_diff.is_binary {
            violations.push(violation(
                1,
                "the G1 wiring pending list changed as a binary diff; it must stay a reviewable text file that only shrinks (ADR-0029)".to_string(),
            ));
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(violation(
                1,
                "the G1 wiring pending list may not be deleted; remove only the lines for wired routes (ADR-0029)".to_string(),
            )),
            FileStatus::Renamed => violations.push(violation(
                1,
                "the G1 wiring pending list may not be renamed or replaced by a rename (ADR-0029)".to_string(),
            )),
            FileStatus::Added if !bootstrap => violations.push(violation(
                1,
                format!(
                    "the G1 wiring pending list may be created only together with {G1_GATE_TEST}; recreating it later would let it grow (ADR-0029)"
                ),
            )),
            FileStatus::Added => {
                if let Some((line, _)) = file_diff.added_lines().get(G1_PENDING_BOOTSTRAP_LINES) {
                    violations.push(violation(
                        *line,
                        format!(
                            "the G1 wiring pending list may be created with at most {G1_PENDING_BOOTSTRAP_LINES} lines; wire the route or capability guard instead (ADR-0029)"
                        ),
                    ));
                }
            }
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    violations.push(violation(
                        line,
                        format!(
                            "added line `{text}` grows the G1 wiring pending list; it may only shrink as routes/capabilities are wired (ADR-0029)"
                        ),
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{G1_GATE_TEST, G1_PENDING_BOOTSTRAP_LINES, G1_PENDING_LIST, G1_PENDING_RULE};
    use crate::lint_diff_text;

    fn rule_hits(diff: &str) -> Vec<usize> {
        lint_diff_text(diff, false)
            .into_iter()
            .filter(|v| v.rule == G1_PENDING_RULE)
            .map(|v| v.line)
            .collect()
    }

    fn modified_diff(body: &str) -> String {
        format!(
            "diff --git a/{G1_PENDING_LIST} b/{G1_PENDING_LIST}\nindex 1111111..2222222 100644\n--- a/{G1_PENDING_LIST}\n+++ b/{G1_PENDING_LIST}\n{body}"
        )
    }

    #[test]
    fn allows_removing_line_and_rejects_adding_line() {
        let shrink =
            modified_diff("@@ -1,2 +1,1 @@\n-gpui GET /api/example\n web POST /api/other\n");
        assert!(rule_hits(&shrink).is_empty());

        let grow = modified_diff("@@ -1,1 +1,2 @@\n gpui GET /api/example\n+web POST /api/new\n");
        assert_eq!(rule_hits(&grow), vec![2]);
    }

    #[test]
    fn rejects_delete_rename_binary_replace_and_readd_without_gate() {
        let deleted = format!(
            "diff --git a/{G1_PENDING_LIST} b/{G1_PENDING_LIST}\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/{G1_PENDING_LIST}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-gpui GET /api/example | unrouted_404\n"
        );
        assert_eq!(rule_hits(&deleted), vec![1]);

        let renamed_away = format!(
            "diff --git a/{G1_PENDING_LIST} b/tools/g1-wiring-pending.old\nrename from {G1_PENDING_LIST}\nrename to tools/g1-wiring-pending.old\n"
        );
        assert_eq!(rule_hits(&renamed_away), vec![1]);

        let renamed_onto = format!(
            "diff --git a/tools/other.txt b/{G1_PENDING_LIST}\nrename from tools/other.txt\nrename to {G1_PENDING_LIST}\n"
        );
        assert_eq!(rule_hits(&renamed_onto), vec![1]);

        let binary = format!(
            "diff --git a/{G1_PENDING_LIST} b/{G1_PENDING_LIST}\nGIT binary patch\nliteral 4\nLcmZQzU|<0R002M$\n\n"
        );
        assert_eq!(rule_hits(&binary), vec![1]);

        let replaced = modified_diff(
            "@@ -1,1 +1,1 @@\n-gpui GET /api/example | unguarded_capability:bots.templates\n+gpui GET /api/example | unrouted_404\n",
        );
        assert_eq!(rule_hits(&replaced), vec![1]);

        let readded = format!(
            "diff --git a/{G1_PENDING_LIST} b/{G1_PENDING_LIST}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{G1_PENDING_LIST}\n@@ -0,0 +1,1 @@\n+gpui GET /api/example | unrouted_404\n"
        );
        assert_eq!(rule_hits(&readded), vec![1]);

        let bootstrap = format!(
            "diff --git a/{G1_GATE_TEST} b/{G1_GATE_TEST}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{G1_GATE_TEST}\n@@ -0,0 +1,1 @@\n+fn test() {{}}\n\
             diff --git a/{G1_PENDING_LIST} b/{G1_PENDING_LIST}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{G1_PENDING_LIST}\n@@ -0,0 +1,1 @@\n+gpui GET /api/example | unrouted_404\n"
        );
        assert!(rule_hits(&bootstrap).is_empty());

        let over_cap_body: String = (0..=G1_PENDING_BOOTSTRAP_LINES)
            .map(|i| format!("+web GET /api/route-{i} | unrouted_404\n"))
            .collect();
        let over_cap = format!(
            "diff --git a/{G1_GATE_TEST} b/{G1_GATE_TEST}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{G1_GATE_TEST}\n@@ -0,0 +1,1 @@\n+fn test() {{}}\n\
             diff --git a/{G1_PENDING_LIST} b/{G1_PENDING_LIST}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{G1_PENDING_LIST}\n@@ -0,0 +1,{} @@\n{over_cap_body}",
            G1_PENDING_BOOTSTRAP_LINES + 1
        );
        assert_eq!(rule_hits(&over_cap), vec![G1_PENDING_BOOTSTRAP_LINES + 1]);
    }
}
