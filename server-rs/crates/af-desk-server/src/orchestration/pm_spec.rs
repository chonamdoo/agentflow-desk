use std::io;
use std::path::Path;

use super::pm_mcp::PmToolError;

const PROJECT_SPEC: &str = ".agent-flow/spec.md";
const TASK_SPEC_DIR: &str = "pm-specs";

#[derive(Debug, PartialEq, Eq)]
enum SpecBaseline {
    ProjectFile,
    ApprovedTask(String),
}

fn is_spec_item(line: &str) -> bool {
    line.strip_prefix("- ")
        .and_then(|rest| rest.split_once(": "))
        .is_some_and(|(_, rest)| rest.contains(" (verify: ") && rest.ends_with(')'))
}

fn task_spec(task: &str) -> String {
    let items: Vec<&str> = task
        .lines()
        .map(str::trim)
        .filter(|line| is_spec_item(line))
        .collect();
    let items = if items.is_empty() {
        let requirement = task.split_whitespace().collect::<Vec<_>>().join(" ");
        format!("- task: {requirement} (verify: manual)")
    } else {
        items.join("\n")
    };
    let request: String = task.lines().map(|line| format!("# {line}\n")).collect();
    format!("{request}\n{items}\n")
}

async fn choose(project: &Path, task: &str) -> io::Result<SpecBaseline> {
    match tokio::fs::symlink_metadata(project.join(PROJECT_SPEC)).await {
        Ok(_) => Ok(SpecBaseline::ProjectFile),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Ok(SpecBaseline::ApprovedTask(task_spec(task)))
        }
        Err(error) => Err(error),
    }
}

pub(super) async fn start_spec(
    data_dir: &Path,
    project: &Path,
    request_id: &str,
    task: &str,
) -> Result<String, PmToolError> {
    let prepared: io::Result<String> = async {
        let text = match choose(project, task).await? {
            SpecBaseline::ProjectFile => return Ok(PROJECT_SPEC.to_string()),
            SpecBaseline::ApprovedTask(text) => text,
        };
        let dir = std::path::absolute(data_dir)?.join(TASK_SPEC_DIR);
        tokio::fs::create_dir_all(&dir).await?;
        let path = dir.join(format!("{request_id}.md"));
        tokio::fs::write(&path, text).await?;
        Ok(path.display().to_string())
    }
    .await;
    prepared.map_err(|error| {
        PmToolError::new(
            "spec_unavailable",
            format!("the task's SPEC could not be prepared, so af start was not called: {error}"),
        )
    })
}
