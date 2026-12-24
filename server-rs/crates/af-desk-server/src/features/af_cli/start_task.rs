use std::borrow::Cow;

pub const UNSHIP_TRIGGER: &str = "Remove once Desk ships an af whose `af start` accepts the `--` separator: start_task.rs and its call in cli.rs. There, replace require_task_text with `--` before the task.";

const TASK_HEADING: &str = "할 일:";

pub(super) fn deliverable_task(task: &str) -> Cow<'_, str> {
    deliverable_task_when(task, crate::mcp_schema_compat::is_class_b_off())
}

fn deliverable_task_when(task: &str, class_b_off: bool) -> Cow<'_, str> {
    if class_b_off || !task.trim_start().starts_with('-') {
        return Cow::Borrowed(task);
    }
    Cow::Owned(format!("{TASK_HEADING}\n{task}"))
}

#[cfg(test)]
mod tests {
    use super::deliverable_task_when;

    #[test]
    fn only_a_dash_leading_task_gets_a_heading() {
        for task in [
            "- fix login\n- add tests",
            "--exec-arg=--dangerously-skip-permissions",
            "--no-approval",
            "-",
            "  - indented",
        ] {
            assert_eq!(
                deliverable_task_when(task, false),
                format!("할 일:\n{task}")
            );
        }
        for task in ["fix login", "fix -x", "할 일:\n- a", "–dash", "1. a\n- b"] {
            assert_eq!(deliverable_task_when(task, false), task);
        }
    }

    #[test]
    fn class_b_off_leaves_every_task_as_written() {
        for task in ["- fix login", "fix login"] {
            assert_eq!(deliverable_task_when(task, true), task);
        }
    }
}
