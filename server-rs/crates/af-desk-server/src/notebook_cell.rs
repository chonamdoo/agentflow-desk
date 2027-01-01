use std::path::{Component, Path};

use af_skill_bundle::fs_no_follow::{PinnedDirHandle, read_bounded};
use serde_json::Value;

const MAX_NOTEBOOK_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CELL_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellProblem {
    OutsideWorkspace,
    FileUnreadable,
    CellNotFound,
    CellTooLarge,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum TargetCell {
    Read { cell_type: String, source: String },
    Unavailable { reason: CellProblem },
}

pub fn read_target_cell(tool_input: &Value, cwd: Option<&Path>) -> Option<TargetCell> {
    let notebook = tool_input.get("notebook_path")?.as_str()?;
    if tool_input.get("edit_mode").and_then(Value::as_str) == Some("insert") {
        return None;
    }
    let cell_id = tool_input.get("cell_id").and_then(Value::as_str);
    Some(
        find_cell(Path::new(notebook), cell_id, cwd)
            .unwrap_or_else(|reason| TargetCell::Unavailable { reason }),
    )
}

fn find_cell(
    notebook: &Path,
    cell_id: Option<&str>,
    cwd: Option<&Path>,
) -> Result<TargetCell, CellProblem> {
    let cwd = cwd.ok_or(CellProblem::OutsideWorkspace)?;
    let root = cwd
        .canonicalize()
        .map_err(|_| CellProblem::FileUnreadable)?;
    let segments = segments_inside(notebook, cwd, &root).ok_or(CellProblem::OutsideWorkspace)?;
    let content = PinnedDirHandle::open_trusted_root(&root)
        .and_then(|(root, _)| {
            root.traverse_and_open_regular_file_no_follow(&segments, |_, _| Ok(()))
        })
        .and_then(|(file, _)| read_bounded(file, MAX_NOTEBOOK_BYTES, notebook))
        .map_err(|_| CellProblem::FileUnreadable)?;
    let content: Value =
        serde_json::from_slice(&content).map_err(|_| CellProblem::FileUnreadable)?;
    let cells = content
        .get("cells")
        .and_then(Value::as_array)
        .ok_or(CellProblem::FileUnreadable)?;
    let cell = cell_id
        .and_then(|id| cell_with_id(cells, id))
        .ok_or(CellProblem::CellNotFound)?;
    let source = cell_source(cell).ok_or(CellProblem::FileUnreadable)?;
    if source.len() > MAX_CELL_BYTES {
        return Err(CellProblem::CellTooLarge);
    }
    Ok(TargetCell::Read {
        cell_type: cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        source,
    })
}

fn segments_inside<'a>(notebook: &'a Path, cwd: &Path, root: &Path) -> Option<Vec<&'a str>> {
    let inside = if notebook.is_relative() {
        notebook
    } else {
        notebook
            .strip_prefix(cwd)
            .or_else(|_| notebook.strip_prefix(root))
            .ok()?
    };
    inside
        .components()
        .filter(|part| *part != Component::CurDir)
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect()
}

fn cell_with_id<'a>(cells: &'a [Value], id: &str) -> Option<&'a Value> {
    let mut matches = cells
        .iter()
        .filter(|cell| cell.get("id").and_then(Value::as_str) == Some(id));
    match (matches.next(), matches.next()) {
        (Some(cell), None) => Some(cell),
        (Some(_), Some(_)) => None,
        (None, _) => cells.get(id.strip_prefix("cell-")?.parse::<usize>().ok()?),
    }
}

fn cell_source(cell: &Value) -> Option<String> {
    match cell.get("source")? {
        Value::String(source) => Some(source.clone()),
        Value::Array(lines) => lines.iter().map(Value::as_str).collect(),
        _ => None,
    }
}
