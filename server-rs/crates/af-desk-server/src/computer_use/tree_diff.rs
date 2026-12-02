use std::collections::HashMap;

use crate::computer_use::protocol::AxNodeSnapshot;

const MAX_DIFF_LINES: usize = 200;

#[derive(Default)]
pub struct TreeDiffStore {
    snapshots: HashMap<(String, String), Vec<AxNodeSnapshot>>,
}

impl TreeDiffStore {
    pub fn record_and_diff(
        &mut self,
        bot_id: &str,
        bundle_id: &str,
        current: Vec<AxNodeSnapshot>,
    ) -> String {
        let key = (bot_id.to_string(), bundle_id.to_string());
        let previous = self.snapshots.get(&key).map(Vec::as_slice);
        let diff = compute_tree_diff(previous, &current);
        self.snapshots.insert(key, current);
        diff
    }

    pub fn clear_bot(&mut self, bot_id: &str) {
        self.snapshots.retain(|(bid, _), _| bid != bot_id);
    }

    pub fn clear_all(&mut self) {
        self.snapshots.clear();
    }
}

pub fn compute_tree_diff(
    previous: Option<&[AxNodeSnapshot]>,
    current: &[AxNodeSnapshot],
) -> String {
    let mut lines: Vec<String> = Vec::new();
    let prev_slice = previous.unwrap_or(&[]);
    let prev_map: HashMap<&str, &AxNodeSnapshot> = prev_slice
        .iter()
        .map(|node| (node.ref_id.as_str(), node))
        .collect();
    let curr_map: HashMap<&str, &AxNodeSnapshot> = current
        .iter()
        .map(|node| (node.ref_id.as_str(), node))
        .collect();

    for node in current {
        if lines.len() >= MAX_DIFF_LINES {
            break;
        }
        match prev_map.get(node.ref_id.as_str()) {
            None => {
                lines.push(format_added_line(node));
            }
            Some(old) => {
                if let Some(changes) = describe_node_changes(old, node) {
                    lines.push(format!("~ {} {} {}", node.ref_id, node.role, changes));
                }
            }
        }
    }

    for old in prev_slice {
        if lines.len() >= MAX_DIFF_LINES {
            break;
        }
        if !curr_map.contains_key(old.ref_id.as_str()) {
            lines.push(format_removed_line(old));
        }
    }

    lines.join("\n")
}

fn format_added_line(node: &AxNodeSnapshot) -> String {
    let label = summarize_label(node);
    if label.is_empty() {
        format!("+ {} {}", node.ref_id, node.role)
    } else {
        format!("+ {} {} {}", node.ref_id, node.role, label)
    }
}

fn format_removed_line(node: &AxNodeSnapshot) -> String {
    let label = summarize_label(node);
    if label.is_empty() {
        format!("- {} {}", node.ref_id, node.role)
    } else {
        format!("- {} {} {}", node.ref_id, node.role, label)
    }
}

fn summarize_label(node: &AxNodeSnapshot) -> String {
    let mut parts = Vec::new();
    if !node.title.is_empty() {
        parts.push(format!("title={:?}", truncate_label(&node.title)));
    }
    if !node.value.is_empty() {
        let shown = if node.redacted {
            "[redacted]".to_string()
        } else {
            truncate_label(&node.value)
        };
        parts.push(format!("value={shown:?}"));
    }
    if node.focused {
        parts.push("focused=true".to_string());
    }
    parts.join(" ")
}

fn describe_node_changes(old: &AxNodeSnapshot, new: &AxNodeSnapshot) -> Option<String> {
    let mut diffs = Vec::new();
    if old.role != new.role {
        diffs.push(format!("role:{:?}->{:?}", old.role, new.role));
    }
    if old.title != new.title {
        diffs.push(format!(
            "title:{:?}->{:?}",
            truncate_label(&old.title),
            truncate_label(&new.title)
        ));
    }
    if old.value != new.value || old.redacted != new.redacted {
        let old_val = if old.redacted {
            "[redacted]".to_string()
        } else {
            truncate_label(&old.value)
        };
        let new_val = if new.redacted {
            "[redacted]".to_string()
        } else {
            truncate_label(&new.value)
        };
        diffs.push(format!("value:{old_val:?}->{new_val:?}"));
    }
    if old.enabled != new.enabled {
        diffs.push(format!("enabled:{}->{}", old.enabled, new.enabled));
    }
    if old.focused != new.focused {
        diffs.push(format!("focused:{}->{}", old.focused, new.focused));
    }
    if frame_changed(old, new) {
        diffs.push(format!(
            "frame:({:.0},{:.0},{:.0}x{:.0})->({:.0},{:.0},{:.0}x{:.0})",
            old.x, old.y, old.width, old.height, new.x, new.y, new.width, new.height
        ));
    }
    if diffs.is_empty() {
        None
    } else {
        Some(diffs.join(" "))
    }
}

fn frame_changed(old: &AxNodeSnapshot, new: &AxNodeSnapshot) -> bool {
    (old.x - new.x).abs() >= 1.0
        || (old.y - new.y).abs() >= 1.0
        || (old.width - new.width).abs() >= 1.0
        || (old.height - new.height).abs() >= 1.0
}

fn truncate_label(raw: &str) -> String {
    let mut chars = raw.chars();
    let prefix: String = chars.by_ref().take(64).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}
