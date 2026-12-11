use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::target::shape;
use super::{RelocationError, SemanticNode, Surface, TraceTargetDescriptor, relocate_target};

#[derive(Debug, Default, Serialize)]
pub struct SemanticDiff {
    pub added: Vec<usize>,
    pub removed: Vec<usize>,
    pub moved: Vec<(usize, usize)>,
    pub changed: Vec<(usize, usize)>,
}

type Identity<'a> = (Surface, &'a str, &'a str, &'a str, Option<&'a str>);

fn identity(n: &SemanticNode) -> Identity<'_> {
    let name = if !n.test_id.is_empty() {
        ""
    } else if !n.label.is_empty() {
        &n.label
    } else {
        &n.placeholder
    };
    (n.surface, &n.kind, &n.test_id, name, n.container.as_deref())
}

pub fn semantic_diff(before: &[SemanticNode], after: &[SemanticNode]) -> SemanticDiff {
    let mut groups = BTreeMap::<Identity<'_>, (Vec<usize>, Vec<usize>)>::new();
    for (i, n) in before.iter().enumerate() {
        groups.entry(identity(n)).or_default().0.push(i);
    }
    for (j, n) in after.iter().enumerate() {
        groups.entry(identity(n)).or_default().1.push(j);
    }
    let mut diff = SemanticDiff::default();
    for (old, mut new) in groups.into_values() {
        if let ([i], [j]) = (old.as_slice(), new.as_slice()) {
            let mut normalized = before[*i].clone();
            normalized.bounds = after[*j].bounds;
            if normalized != after[*j] {
                diff.changed.push((*i, *j));
            } else if before[*i].bounds != after[*j].bounds {
                diff.moved.push((*i, *j));
            }
            continue;
        }
        for i in old {
            if let Some(pos) = new.iter().position(|j| before[i] == after[*j]) {
                new.swap_remove(pos);
            } else {
                diff.removed.push(i);
            }
        }
        diff.added.extend(new);
    }
    diff.added.sort_unstable();
    diff.removed.sort_unstable();
    diff.moved.sort_unstable();
    diff.changed.sort_unstable();
    diff
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Anchor {
    pub target: TraceTargetDescriptor,
    pub text: Option<String>,
    pub value: Option<String>,
    pub label: Option<String>,
    pub focused: bool,
    pub disabled: bool,
    pub selected: bool,
    pub checked: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeltaAnchors {
    pub end_anchors: Vec<Anchor>,
    pub gone_anchors: Vec<TraceTargetDescriptor>,
}

fn stable(s: &str) -> Option<String> {
    let timestamp = s.as_bytes().windows(10).any(|w| {
        w.iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    });
    (!timestamp && shape(s) == s).then(|| s.to_owned())
}

fn descriptor(
    nodes: &[SemanticNode],
    index: usize,
) -> Result<TraceTargetDescriptor, RelocationError> {
    let mut target =
        TraceTargetDescriptor::from_nodes(nodes, index).ok_or(RelocationError::TargetNotFound)?;
    target.text = stable(&target.text).unwrap_or_default();
    target.label = stable(&target.label).unwrap_or_default();
    target.placeholder = stable(&target.placeholder).unwrap_or_default();
    relocate_target(&target, nodes)?;
    Ok(target)
}

pub fn compute_delta_anchors(
    before: &[SemanticNode],
    after: &[SemanticNode],
) -> Result<DeltaAnchors, RelocationError> {
    let diff = semantic_diff(before, after);
    let mut end_anchors = Vec::new();
    for i in diff
        .added
        .into_iter()
        .chain(diff.changed.into_iter().map(|(_, j)| j))
    {
        let n = &after[i];
        end_anchors.push(Anchor {
            target: descriptor(after, i)?,
            text: stable(&n.text),
            value: stable(&n.value),
            label: stable(&n.label),
            focused: n.focused,
            disabled: n.disabled,
            selected: n.selected,
            checked: n.checked,
        });
    }
    end_anchors.sort_by_key(|a| !matches!(a.target.kind.as_str(), "alert" | "status"));
    let gone_anchors = diff
        .removed
        .into_iter()
        .map(|i| descriptor(before, i))
        .collect::<Result<_, _>>()?;
    Ok(DeltaAnchors {
        end_anchors,
        gone_anchors,
    })
}

pub fn verify_delta_anchors(anchors: &DeltaAnchors, nodes: &[SemanticNode]) -> Result<(), String> {
    for anchor in &anchors.end_anchors {
        let (i, _) =
            relocate_target(&anchor.target, nodes).map_err(|e| format!("endAnchors: {e:?}"))?;
        let n = &nodes[i];
        if anchor.text.as_ref().is_some_and(|s| s != &n.text)
            || anchor.value.as_ref().is_some_and(|s| s != &n.value)
            || anchor.label.as_ref().is_some_and(|s| s != &n.label)
            || anchor.focused != n.focused
            || anchor.disabled != n.disabled
            || anchor.checked != n.checked
            || anchor.selected != n.selected
        {
            return Err(format!("endAnchors: control {i} changed"));
        }
    }
    for target in &anchors.gone_anchors {
        if relocate_target(target, nodes) != Err(RelocationError::TargetNotFound) {
            return Err("goneAnchors: control still present or ambiguous".to_owned());
        }
    }
    Ok(())
}
