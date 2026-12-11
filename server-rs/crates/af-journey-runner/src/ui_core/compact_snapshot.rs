use std::collections::BTreeMap;

use super::{SemanticNode, TraceTargetDescriptor};

const MAX_LINES: usize = 30;
const MAX_BYTES: usize = 24_000;

pub struct RedactedNode {
    node: SemanticNode,
    pixel_mask_required: bool,
}

impl RedactedNode {
    pub(super) fn from_safe(node: SemanticNode) -> Self {
        Self {
            pixel_mask_required: node.secure,
            node,
        }
    }
}

pub struct CompactSnapshot {
    pub snapshot: String,
    pub refs: BTreeMap<String, TraceTargetDescriptor>,
    pub node_count: usize,
    pub folded_count: usize,
    pub secure_node_count: usize,
}

impl CompactSnapshot {
    pub fn verify_pixel_masks(&self, masked_region_count: usize) -> Result<(), &'static str> {
        if self.secure_node_count > masked_region_count {
            return Err("MASKING_UNPROVEN");
        }
        Ok(())
    }
}

fn clip(input: &str) -> String {
    input
        .chars()
        .take(60)
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn render(index: usize, n: &SemanticNode) -> String {
    let display = [&n.label, &n.placeholder, &n.text, &n.value]
        .into_iter()
        .find(|s| !s.is_empty());
    let mut line = format!("@e{} [{}]", index + 1, clip(&n.kind));
    if let Some(display) = display {
        line.push(' ');
        line.push_str(&serde_json::Value::String(clip(display)).to_string());
    }
    if !n.test_id.is_empty() {
        line.push_str(" #");
        line.push_str(&clip(&n.test_id));
    }
    if let Some([x, y, w, h]) = n.bounds {
        line.push_str(&format!(" @{x},{y} {w}x{h}"));
    }
    for (show, state) in [
        (n.focused, " focused"),
        (n.selected, " selected"),
        (n.disabled, " disabled"),
    ] {
        if show {
            line.push_str(state);
        }
    }
    line.chars().take(250).collect()
}

fn protected(n: &SemanticNode) -> bool {
    n.focused || n.selected
}

fn fold_marker(count: usize) -> String {
    format!("… {count} similar folded …")
}

pub fn compact_snapshot(input: &[RedactedNode]) -> Result<CompactSnapshot, &'static str> {
    snapshot_page(input, None)
}

pub(super) fn snapshot_page(
    input: &[RedactedNode],
    page_offset: Option<usize>,
) -> Result<CompactSnapshot, &'static str> {
    let nodes = input.iter().map(|n| n.node.clone()).collect::<Vec<_>>();
    let mut candidates = Vec::new();
    if let Some(offset) = page_offset {
        candidates.extend(
            nodes
                .iter()
                .enumerate()
                .skip(offset)
                .take(MAX_LINES)
                .map(|(i, n)| (Some(i), false, render(i, n))),
        );
    } else {
        let mut offset = 0;
        for siblings in nodes.chunk_by(|a, b| {
            a.surface == b.surface && a.container == b.container && a.kind == b.kind
        }) {
            let mut skipped = 0;
            for (i, n) in siblings.iter().enumerate() {
                if siblings.len() > 12 && i >= 6 && i + 2 < siblings.len() && !protected(n) {
                    skipped += 1;
                    continue;
                }
                if skipped > 0 {
                    candidates.push((None, false, fold_marker(skipped)));
                    skipped = 0;
                }
                candidates.push((Some(offset + i), protected(n), render(offset + i, n)));
            }
            offset += siblings.len();
        }
    }
    let mut reserved_lines = 0;
    let mut reserved_bytes = 0;
    for (_, _, line) in candidates.iter().filter(|(_, keep, _)| *keep) {
        reserved_lines += 1;
        reserved_bytes += line.len() + 1;
    }
    if reserved_lines > MAX_LINES || reserved_bytes > MAX_BYTES + 1 {
        return Err("SNAPSHOT_BUDGET_EXCEEDED");
    }
    let mut lines = Vec::new();
    let mut bytes = 0;
    let mut refs = BTreeMap::new();
    for (index, keep, line) in candidates {
        let cost = line.len() + 1;
        if keep {
            reserved_lines -= 1;
            reserved_bytes -= cost;
        } else if lines.len() + reserved_lines >= MAX_LINES
            || bytes + cost + reserved_bytes > MAX_BYTES + 1
        {
            continue;
        }
        bytes += cost;
        lines.push(line);
        if let Some(index) = index {
            let target =
                TraceTargetDescriptor::from_nodes(&nodes, index).ok_or("TargetNotFound")?;
            refs.insert(format!("@e{}", index + 1), target);
        }
    }
    Ok(CompactSnapshot {
        snapshot: lines.join("\n"),
        node_count: nodes.len(),
        folded_count: nodes.len() - refs.len(),
        refs,
        secure_node_count: input.iter().filter(|n| n.pixel_mask_required).count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_reserves_space_for_selected_and_focused_nodes() {
        let mut nodes = Vec::new();
        for i in 0..600 {
            let node = serde_json::from_value(serde_json::json!({
                "surface":"web","kind":"button","container": if i < 250 { "run".to_string() } else { i.to_string() },
                "focused":i==156,"selected":i==599,"testId":format!("id-{i}"),"label":"한".repeat(120)
            })).unwrap();
            nodes.push(RedactedNode {
                node,
                pixel_mask_required: i == 3,
            });
        }
        let result = compact_snapshot(&nodes).unwrap();
        assert!(result.snapshot.len() <= MAX_BYTES);
        assert!(result.snapshot.lines().count() <= MAX_LINES);
        assert!(result.snapshot.contains("similar folded"));
        assert!(!result.snapshot.contains(&"한".repeat(61)));
        assert_eq!(result.refs["@e157"].test_id, "id-156");
        assert_eq!(result.refs["@e600"].test_id, "id-599");
        assert_eq!(result.node_count, result.refs.len() + result.folded_count);
        assert_eq!(result.verify_pixel_masks(0), Err("MASKING_UNPROVEN"));
        assert_eq!(result.verify_pixel_masks(1), Ok(()));
    }
}
