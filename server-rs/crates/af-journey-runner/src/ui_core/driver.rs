use serde::{Deserialize, Serialize};

use super::{ReplayError, SemanticNode, UiSurfaceDriver};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Tap,
    Fill { value: String },
    Select { value: String },
    Press { key: String },
}

#[derive(Default)]
pub struct SnapshotFixtureDriver {
    nodes: Vec<SemanticNode>,
}

impl SnapshotFixtureDriver {
    pub fn new(nodes: Vec<SemanticNode>) -> Self {
        Self { nodes }
    }

    pub fn nodes(&self) -> &[SemanticNode] {
        &self.nodes
    }

    pub fn act(&mut self, index: usize, action: &Action) -> Result<(), String> {
        let node = self.nodes.get_mut(index).ok_or("TargetNotFound")?;
        if node.disabled {
            return Err("target is disabled".into());
        }
        match action {
            Action::Tap => activate(node),
            Action::Fill { value } => {
                if !matches!(
                    node.kind.as_str(),
                    "textbox" | "searchbox" | "textarea" | "input" | "textfield"
                ) {
                    return Err("target does not accept text".into());
                }
                node.value.clone_from(value);
            }
            Action::Select { value } => {
                if !matches!(
                    node.kind.as_str(),
                    "combobox" | "listbox" | "select" | "option"
                ) {
                    return Err("target does not accept selection".into());
                }
                node.value.clone_from(value);
                node.selected = true;
            }
            Action::Press { key } => match key.as_str() {
                "Enter" | "Space" | " " => activate(node),
                "Backspace"
                    if matches!(
                        node.kind.as_str(),
                        "textbox" | "searchbox" | "textarea" | "input" | "textfield"
                    ) =>
                {
                    node.value.pop();
                }
                _ => return Err("unsupported fixture key".into()),
            },
        }
        for (i, node) in self.nodes.iter_mut().enumerate() {
            node.focused = i == index;
        }
        Ok(())
    }
}

fn activate(node: &mut SemanticNode) {
    if let Some(checked) = &mut node.checked {
        *checked = node.kind == "radio" || !*checked;
    }
    if node.kind == "option" || node.kind == "tab" {
        node.selected = true;
    }
}

impl UiSurfaceDriver for SnapshotFixtureDriver {
    async fn observe(&mut self) -> Result<&[SemanticNode], ReplayError> {
        Ok(self.nodes())
    }

    async fn apply(&mut self, index: usize, action: &Action) -> Result<(), ReplayError> {
        self.act(index, action).map_err(ReplayError::Assertion)
    }
}
