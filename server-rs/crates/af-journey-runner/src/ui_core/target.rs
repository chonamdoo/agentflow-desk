use serde::{Deserialize, Serialize};

use super::{SemanticNode, Surface};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub index: usize,
    pub of: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TraceTargetDescriptor {
    pub surface: Surface,
    #[serde(default)]
    pub test_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub text: String,
    pub container: Option<String>,
    pub position: Option<Position>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RelocationError {
    TargetNotFound,
    TargetAmbiguous { count: usize },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Tier {
    Strict,
    Semantic,
    Shape,
}

fn uuid_prefix(input: &str) -> bool {
    let bytes = input.as_bytes();
    bytes.len() >= 36
        && bytes[..36].iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && bytes.get(36).is_none_or(|b| !b.is_ascii_alphanumeric())
}

pub(super) fn shape(input: &str) -> String {
    let mut result = String::new();
    let mut rest = input;
    while !rest.is_empty() {
        if uuid_prefix(rest) {
            result.push('#');
            rest = &rest[36..];
            continue;
        }
        let len = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        if len == 0 {
            let ch = rest.chars().next().unwrap();
            result.push(ch);
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        let (segment, tail) = rest.split_at(len);
        let hex = segment.strip_prefix("0x").unwrap_or(segment);
        if hex.len() >= 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            result.push('#');
        } else {
            result.push_str(segment);
        }
        rest = tail;
    }
    result
}

impl TraceTargetDescriptor {
    pub fn from_nodes(nodes: &[SemanticNode], index: usize) -> Option<Self> {
        let n = nodes.get(index)?;
        let mut target = Self {
            surface: n.surface,
            test_id: n.test_id.clone(),
            kind: n.kind.clone(),
            label: n.label.clone(),
            placeholder: n.placeholder.clone(),
            text: n.text.clone(),
            container: n.container.clone(),
            position: None,
        };
        let pattern = shape(&n.test_id);
        if pattern != n.test_id && n.container.as_deref().is_some_and(|c| !c.is_empty()) {
            let siblings = target.shaped(nodes, &pattern);
            target.position = siblings
                .iter()
                .position(|&i| i == index)
                .map(|index| Position {
                    index,
                    of: siblings.len(),
                });
        }
        Some(target)
    }

    fn scoped(&self, node: &SemanticNode) -> bool {
        self.surface == node.surface
            && (self.kind.is_empty() || self.kind == node.kind)
            && self
                .container
                .as_deref()
                .filter(|c| !c.is_empty())
                .is_none_or(|c| Some(c) == node.container.as_deref())
    }

    fn shaped(&self, nodes: &[SemanticNode], pattern: &str) -> Vec<usize> {
        nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (self.scoped(n) && shape(&n.test_id) == pattern).then_some(i))
            .collect()
    }
}

fn unique(matches: &[usize], tier: Tier) -> Result<(usize, Tier), RelocationError> {
    match matches {
        [] => Err(RelocationError::TargetNotFound),
        [i] => Ok((*i, tier)),
        many => Err(RelocationError::TargetAmbiguous { count: many.len() }),
    }
}

pub fn relocate_target(
    target: &TraceTargetDescriptor,
    nodes: &[SemanticNode],
) -> Result<(usize, Tier), RelocationError> {
    let matches = |predicate: &dyn Fn(&SemanticNode) -> bool| -> Vec<usize> {
        nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (target.scoped(n) && predicate(n)).then_some(i))
            .collect()
    };
    let strict = matches(&|n| {
        !target.test_id.is_empty()
            && target.test_id == n.test_id
            && (target.label.is_empty() || target.label == n.label)
    });
    if !strict.is_empty() {
        return unique(&strict, Tier::Strict);
    }
    let semantic = matches(&|n| {
        if target.kind.is_empty() {
            return false;
        }
        if !target.label.is_empty() {
            target.label == n.label
        } else if !target.placeholder.is_empty() {
            target.placeholder == n.placeholder
        } else {
            !target.text.is_empty() && target.text == n.text
        }
    });
    if semantic.len() == 1 || (!semantic.is_empty() && target.position.is_none()) {
        return unique(&semantic, Tier::Semantic);
    }
    let pattern = shape(&target.test_id);
    if let Some(position) = target.position
        && target.container.as_deref().is_some_and(|c| !c.is_empty())
        && pattern != target.test_id
    {
        let siblings = target.shaped(nodes, &pattern);
        if siblings.len() == position.of
            && let Some(&index) = siblings.get(position.index)
            && (semantic.is_empty() || semantic.contains(&index))
        {
            return Ok((index, Tier::Shape));
        }
        if semantic.is_empty() && siblings.len() > 1 {
            return Err(RelocationError::TargetAmbiguous {
                count: siblings.len(),
            });
        }
    }
    unique(&semantic, Tier::Semantic)
}
