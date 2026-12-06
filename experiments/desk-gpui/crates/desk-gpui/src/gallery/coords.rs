use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::glob_match;

pub const COORD_TOLERANCE: f32 = 0.5;
const TEXT_PREVIEW_CHARS: usize = 48;

#[derive(Debug, Clone, Deserialize)]
pub struct TreeDump {
    pub items: Vec<TreeItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TreeItem {
    pub key: String,
    pub frame: [f32; 4],
    pub nodes: Vec<TreeNode>,
    #[serde(default)]
    pub violations: Vec<TreeViolation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TreeNode {
    pub parent: Option<u32>,
    pub kind: String,
    pub id: Option<String>,
    pub source: Option<String>,
    pub bounds: [f32; 4],
    #[serde(default)]
    pub clip: [f32; 4],
    #[serde(default)]
    pub mask: Option<[f32; 4]>,
    #[serde(default)]
    pub border: [f32; 4],
    #[serde(default)]
    pub padding: [f32; 4],
    #[serde(default)]
    pub gap: Option<[f32; 2]>,
    #[serde(default)]
    pub flow: String,
    #[serde(default)]
    pub scroll: Option<[bool; 2]>,
    #[serde(default)]
    pub interactive: bool,
    #[serde(default)]
    pub text: Option<TreeText>,
    #[serde(default)]
    pub colors: Option<[String; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TreeText {
    pub text: String,
    #[serde(default)]
    pub chars: usize,
    #[serde(default)]
    pub lines: usize,
    #[serde(default)]
    pub size: f32,
    #[serde(default)]
    pub line_height: f32,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub shaped: [f32; 2],
}

#[derive(Debug, Clone, Deserialize)]
pub struct TreeViolation {
    pub rule: String,
    pub node: usize,
    pub over: f32,
}

#[derive(Debug, Clone, Default)]
pub struct KeyFilter {
    pub only: Option<String>,
    pub viewport: Option<(f32, f32)>,
    pub theme: Option<String>,
}

impl KeyFilter {
    pub fn is_empty(&self) -> bool {
        self.only.is_none() && self.viewport.is_none() && self.theme.is_none()
    }

    pub fn matches_key(&self, key: &str) -> bool {
        if self.is_empty() {
            return true;
        }
        let Some(parsed) = parse_item_key(key) else {
            return false;
        };
        if let Some(pattern) = self.only.as_deref()
            && !glob_match(pattern, &parsed.entry)
            && (pattern.contains('/') || !glob_match(pattern, &parsed.screen))
        {
            return false;
        }
        if let Some((want_w, want_h)) = self.viewport {
            let Some((w, h)) = parsed.viewport_dims else {
                return false;
            };
            if (w - want_w).abs() > 0.01 || (h - want_h).abs() > 0.01 {
                return false;
            }
        }
        if let Some(want_theme) = self.theme.as_deref()
            && parsed.theme != want_theme
        {
            return false;
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedKey {
    pub screen: String,
    pub state: String,
    pub entry: String,
    pub viewport: String,
    pub viewport_dims: Option<(f32, f32)>,
    pub theme: String,
}

pub fn parse_item_key(key: &str) -> Option<ParsedKey> {
    let (entry, variant) = key.split_once('@')?;
    let (screen, state) = entry.split_once('/')?;
    let (viewport, theme) = variant.rsplit_once('/')?;
    let viewport_dims = viewport
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)));
    Some(ParsedKey {
        screen: screen.to_string(),
        state: state.to_string(),
        entry: entry.to_string(),
        viewport: viewport.to_string(),
        viewport_dims,
        theme: theme.to_string(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaKind {
    Moved,
    Added,
    Removed,
}

impl DeltaKind {
    pub fn label_ko(self) -> &'static str {
        match self {
            DeltaKind::Moved => "이동",
            DeltaKind::Added => "추가",
            DeltaKind::Removed => "삭제",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemChangeKind {
    Modified,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeDelta {
    pub kind: DeltaKind,
    pub id: Option<String>,
    pub id_path: String,
    pub source: Option<String>,
    pub node_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub before: Option<[f32; 4]>,
    pub after: Option<[f32; 4]>,
    pub max_delta_px: f32,
    #[serde(skip_serializing)]
    pub base_index: Option<usize>,
    #[serde(skip_serializing)]
    pub head_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ItemDiff {
    pub key: String,
    pub screen: String,
    pub entry: String,
    pub change_kind: Option<ItemChangeKind>,
    pub base_hash: Option<String>,
    pub head_hash: Option<String>,
    pub deltas: Vec<NodeDelta>,
    pub signature: Vec<ChangeSigNode>,
    pub base_frame: Option<[f32; 4]>,
    pub head_frame: Option<[f32; 4]>,
    pub base_nodes: Vec<TreeNode>,
    pub head_nodes: Vec<TreeNode>,
}

impl ItemDiff {
    pub fn is_changed(&self) -> bool {
        self.change_kind.is_some()
    }

    pub fn max_delta_px(&self) -> f32 {
        clean_float(self.deltas.iter().fold(0.0_f32, |acc, delta| {
            if !acc.is_finite() || !delta.max_delta_px.is_finite() {
                f32::INFINITY
            } else {
                acc.max(delta.max_delta_px)
            }
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChangeSigNode {
    pub kind: DeltaKind,
    pub id_path: String,
    pub source_file: String,
    pub node_kind: String,
    pub sib_path: String,
    pub occ: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupItemRef {
    pub key: String,
    pub base_hash: Option<String>,
    pub head_hash: Option<String>,
    pub change_kind: ItemChangeKind,
    pub max_delta_px: f32,
}

#[derive(Debug, Clone)]
pub struct DiffGroup {
    pub id: String,
    pub screen: String,
    pub entry: String,
    pub status: &'static str,
    pub variant_count: usize,
    pub label: String,
    pub representative_key: String,
    pub items: Vec<GroupItemRef>,
    pub deltas: Vec<NodeDelta>,
    pub representative_base_frame: Option<[f32; 4]>,
    pub representative_head_frame: Option<[f32; 4]>,
    pub representative_base_nodes: Vec<TreeNode>,
    pub representative_head_nodes: Vec<TreeNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScreenSummary {
    pub screen: String,
    pub status: &'static str,
    pub changed_items: usize,
    pub total_items: usize,
    pub changed_groups: usize,
}

#[derive(Debug, Clone)]
pub struct CoordDiffReport {
    pub total_items: usize,
    pub changed_items: usize,
    pub unchanged_items: usize,
    pub screens: Vec<ScreenSummary>,
    pub groups: Vec<DiffGroup>,
}

pub fn diff_trees(base: &TreeDump, head: &TreeDump, filter: &KeyFilter) -> CoordDiffReport {
    let mut base_map: BTreeMap<&str, &TreeItem> = BTreeMap::new();
    for item in &base.items {
        if filter.matches_key(&item.key) {
            base_map.insert(item.key.as_str(), item);
        }
    }
    let mut head_map: BTreeMap<&str, &TreeItem> = BTreeMap::new();
    for item in &head.items {
        if filter.matches_key(&item.key) {
            head_map.insert(item.key.as_str(), item);
        }
    }

    let mut all_keys: BTreeSet<&str> = BTreeSet::new();
    all_keys.extend(base_map.keys().copied());
    all_keys.extend(head_map.keys().copied());

    let mut item_diffs: Vec<ItemDiff> = Vec::with_capacity(all_keys.len());
    for key in all_keys {
        let base_item = base_map.get(key).copied();
        let head_item = head_map.get(key).copied();
        item_diffs.push(diff_item(key, base_item, head_item));
    }

    let total_items = item_diffs.len();
    let changed_items = item_diffs.iter().filter(|item| item.is_changed()).count();
    let unchanged_items = total_items - changed_items;

    let mut screen_totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for item in &item_diffs {
        let counts = screen_totals.entry(item.screen.clone()).or_insert((0, 0));
        counts.0 += 1;
        if item.is_changed() {
            counts.1 += 1;
        }
    }

    let groups = fold_groups(item_diffs);

    let mut screen_groups: BTreeMap<String, usize> = BTreeMap::new();
    for group in &groups {
        *screen_groups.entry(group.screen.clone()).or_insert(0) += 1;
    }

    let screens: Vec<ScreenSummary> = screen_totals
        .into_iter()
        .map(|(screen, (total, changed))| {
            let group_count = screen_groups.get(&screen).copied().unwrap_or(0);
            ScreenSummary {
                screen,
                status: if changed > 0 { "바뀜" } else { "같음" },
                changed_items: changed,
                total_items: total,
                changed_groups: group_count,
            }
        })
        .collect();

    CoordDiffReport {
        total_items,
        changed_items,
        unchanged_items,
        screens,
        groups,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    entry: String,
    change_kind: ItemChangeKind,
    signature: Vec<ChangeSigNode>,
}

fn fold_groups(item_diffs: Vec<ItemDiff>) -> Vec<DiffGroup> {
    let mut buckets: BTreeMap<GroupKey, Vec<ItemDiff>> = BTreeMap::new();
    for item in item_diffs {
        let Some(change_kind) = item.change_kind else {
            continue;
        };
        let key = GroupKey {
            entry: item.entry.clone(),
            change_kind,
            signature: item.signature.clone(),
        };
        buckets.entry(key).or_default().push(item);
    }

    let mut raw_groups: Vec<(String, String, Vec<ItemDiff>)> = buckets
        .into_values()
        .map(|mut members| {
            members.sort_by(|a, b| a.key.cmp(&b.key));
            let entry = members[0].entry.clone();
            let rep_key = members[0].key.clone();
            (entry, rep_key, members)
        })
        .collect();
    raw_groups.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));

    raw_groups
        .into_iter()
        .enumerate()
        .map(|(index, (_, _, mut members))| {
            let variant_count = members.len();
            let label = if variant_count == 1 {
                "1장에서 변화".to_string()
            } else {
                format!("{variant_count}장에서 같은 변화")
            };
            let items: Vec<GroupItemRef> = members
                .iter()
                .map(|member| GroupItemRef {
                    key: member.key.clone(),
                    base_hash: member.base_hash.clone(),
                    head_hash: member.head_hash.clone(),
                    change_kind: member.change_kind.unwrap_or(ItemChangeKind::Modified),
                    max_delta_px: member.max_delta_px(),
                })
                .collect();
            let rep = members.remove(0);
            DiffGroup {
                id: format!("group-{}", index + 1),
                screen: rep.screen,
                entry: rep.entry,
                status: "바뀜",
                variant_count,
                label,
                representative_key: rep.key,
                items,
                deltas: rep.deltas,
                representative_base_frame: rep.base_frame,
                representative_head_frame: rep.head_frame,
                representative_base_nodes: rep.base_nodes,
                representative_head_nodes: rep.head_nodes,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
struct IndexedNode {
    index: usize,
    id_path: String,
    source_full: String,
    source_file: String,
    node_kind: String,
    sib_path: String,
    occ_exact: usize,
    occ_file: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ExactKey {
    id_path: String,
    source_full: String,
    node_kind: String,
    sib_path: String,
    occ: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FileKey {
    id_path: String,
    source_file: String,
    node_kind: String,
    sib_path: String,
    occ: usize,
}

impl IndexedNode {
    fn exact_key(&self) -> ExactKey {
        ExactKey {
            id_path: self.id_path.clone(),
            source_full: self.source_full.clone(),
            node_kind: self.node_kind.clone(),
            sib_path: self.sib_path.clone(),
            occ: self.occ_exact,
        }
    }

    fn file_key_base(&self) -> FileKey {
        FileKey {
            id_path: self.id_path.clone(),
            source_file: self.source_file.clone(),
            node_kind: self.node_kind.clone(),
            sib_path: self.sib_path.clone(),
            occ: 0,
        }
    }

    fn sig_node(&self, kind: DeltaKind) -> ChangeSigNode {
        ChangeSigNode {
            kind,
            id_path: self.id_path.clone(),
            source_file: self.source_file.clone(),
            node_kind: self.node_kind.clone(),
            sib_path: self.sib_path.clone(),
            occ: self.occ_file,
        }
    }
}

fn diff_item(key: &str, base: Option<&TreeItem>, head: Option<&TreeItem>) -> ItemDiff {
    let parsed = parse_item_key(key);
    let screen = parsed
        .as_ref()
        .map_or_else(|| key.to_string(), |p| p.screen.clone());
    let entry = parsed
        .as_ref()
        .map_or_else(|| key.to_string(), |p| p.entry.clone());
    let base_hash = base.map(canonical_item_hash);
    let head_hash = head.map(canonical_item_hash);

    match (base, head) {
        (None, Some(head_item)) => {
            let indexed = index_nodes(&head_item.nodes);
            let mut deltas = Vec::with_capacity(indexed.len());
            let mut sig = BTreeSet::new();
            for entry_node in &indexed {
                let node = &head_item.nodes[entry_node.index];
                sig.insert(entry_node.sig_node(DeltaKind::Added));
                deltas.push(NodeDelta {
                    kind: DeltaKind::Added,
                    id: nearest_stable_id(&head_item.nodes, entry_node.index),
                    id_path: entry_node.id_path.clone(),
                    source: nearest_source(&head_item.nodes, entry_node.index),
                    node_kind: node.kind.clone(),
                    text: text_preview(node),
                    before: None,
                    after: Some(clean_rect(node.bounds)),
                    max_delta_px: 0.0,
                    base_index: None,
                    head_index: Some(entry_node.index),
                });
            }
            ItemDiff {
                key: key.to_string(),
                screen,
                entry,
                change_kind: Some(ItemChangeKind::Added),
                base_hash,
                head_hash,
                deltas,
                signature: sig.into_iter().collect(),
                base_frame: None,
                head_frame: Some(clean_rect(head_item.frame)),
                base_nodes: Vec::new(),
                head_nodes: head_item.nodes.clone(),
            }
        }
        (Some(base_item), None) => {
            let indexed = index_nodes(&base_item.nodes);
            let mut deltas = Vec::with_capacity(indexed.len());
            let mut sig = BTreeSet::new();
            for entry_node in &indexed {
                let node = &base_item.nodes[entry_node.index];
                sig.insert(entry_node.sig_node(DeltaKind::Removed));
                deltas.push(NodeDelta {
                    kind: DeltaKind::Removed,
                    id: nearest_stable_id(&base_item.nodes, entry_node.index),
                    id_path: entry_node.id_path.clone(),
                    source: nearest_source(&base_item.nodes, entry_node.index),
                    node_kind: node.kind.clone(),
                    text: text_preview(node),
                    before: Some(clean_rect(node.bounds)),
                    after: None,
                    max_delta_px: 0.0,
                    base_index: Some(entry_node.index),
                    head_index: None,
                });
            }
            ItemDiff {
                key: key.to_string(),
                screen,
                entry,
                change_kind: Some(ItemChangeKind::Removed),
                base_hash,
                head_hash,
                deltas,
                signature: sig.into_iter().collect(),
                base_frame: Some(clean_rect(base_item.frame)),
                head_frame: None,
                base_nodes: base_item.nodes.clone(),
                head_nodes: Vec::new(),
            }
        }
        (Some(base_item), Some(head_item)) => {
            let (deltas, sig) = compare_node_lists(&base_item.nodes, &head_item.nodes);
            let changed = !deltas.is_empty();
            ItemDiff {
                key: key.to_string(),
                screen,
                entry,
                change_kind: changed.then_some(ItemChangeKind::Modified),
                base_hash,
                head_hash,
                deltas,
                signature: sig,
                base_frame: Some(clean_rect(base_item.frame)),
                head_frame: Some(clean_rect(head_item.frame)),
                base_nodes: if changed {
                    base_item.nodes.clone()
                } else {
                    Vec::new()
                },
                head_nodes: if changed {
                    head_item.nodes.clone()
                } else {
                    Vec::new()
                },
            }
        }
        (None, None) => ItemDiff {
            key: key.to_string(),
            screen,
            entry,
            change_kind: None,
            base_hash,
            head_hash,
            deltas: Vec::new(),
            signature: Vec::new(),
            base_frame: None,
            head_frame: None,
            base_nodes: Vec::new(),
            head_nodes: Vec::new(),
        },
    }
}

fn compare_node_lists(
    base_nodes: &[TreeNode],
    head_nodes: &[TreeNode],
) -> (Vec<NodeDelta>, Vec<ChangeSigNode>) {
    let base_indexed = index_nodes(base_nodes);
    let head_indexed = index_nodes(head_nodes);

    let mut base_matched = vec![false; base_indexed.len()];
    let mut head_matched = vec![false; head_indexed.len()];
    let mut pairs: Vec<(usize, usize)> = Vec::new();

    let mut head_by_exact: BTreeMap<ExactKey, usize> = BTreeMap::new();
    for (hi, h_node) in head_indexed.iter().enumerate() {
        head_by_exact.insert(h_node.exact_key(), hi);
    }
    for (bi, b_node) in base_indexed.iter().enumerate() {
        if let Some(&hi) = head_by_exact.get(&b_node.exact_key())
            && !head_matched[hi]
        {
            base_matched[bi] = true;
            head_matched[hi] = true;
            pairs.push((bi, hi));
        }
    }

    let mut head_by_file: BTreeMap<FileKey, VecDeque<usize>> = BTreeMap::new();
    for (hi, h_node) in head_indexed.iter().enumerate() {
        if !head_matched[hi] {
            head_by_file
                .entry(h_node.file_key_base())
                .or_default()
                .push_back(hi);
        }
    }
    for (bi, b_node) in base_indexed.iter().enumerate() {
        if !base_matched[bi]
            && let Some(queue) = head_by_file.get_mut(&b_node.file_key_base())
            && let Some(hi) = queue.pop_front()
        {
            base_matched[bi] = true;
            head_matched[hi] = true;
            pairs.push((bi, hi));
        }
    }

    let mut deltas = Vec::new();
    let mut sig: BTreeSet<ChangeSigNode> = BTreeSet::new();

    for (bi, hi) in pairs {
        let b_node = &base_nodes[bi];
        let h_node = &head_nodes[hi];
        let delta = max_edge_delta(b_node.bounds, h_node.bounds);
        if !delta.is_finite() || delta > COORD_TOLERANCE {
            sig.insert(head_indexed[hi].sig_node(DeltaKind::Moved));
            deltas.push(NodeDelta {
                kind: DeltaKind::Moved,
                id: nearest_stable_id(head_nodes, hi).or_else(|| nearest_stable_id(base_nodes, bi)),
                id_path: head_indexed[hi].id_path.clone(),
                source: nearest_source(head_nodes, hi).or_else(|| nearest_source(base_nodes, bi)),
                node_kind: h_node.kind.clone(),
                text: text_preview(h_node).or_else(|| text_preview(b_node)),
                before: Some(clean_rect(b_node.bounds)),
                after: Some(clean_rect(h_node.bounds)),
                max_delta_px: clean_float(delta),
                base_index: Some(bi),
                head_index: Some(hi),
            });
        }
    }

    for (bi, b_entry) in base_indexed.iter().enumerate() {
        if !base_matched[bi] {
            let b_node = &base_nodes[bi];
            sig.insert(b_entry.sig_node(DeltaKind::Removed));
            deltas.push(NodeDelta {
                kind: DeltaKind::Removed,
                id: nearest_stable_id(base_nodes, bi),
                id_path: b_entry.id_path.clone(),
                source: nearest_source(base_nodes, bi),
                node_kind: b_node.kind.clone(),
                text: text_preview(b_node),
                before: Some(clean_rect(b_node.bounds)),
                after: None,
                max_delta_px: 0.0,
                base_index: Some(bi),
                head_index: None,
            });
        }
    }

    for (hi, h_entry) in head_indexed.iter().enumerate() {
        if !head_matched[hi] {
            let h_node = &head_nodes[hi];
            sig.insert(h_entry.sig_node(DeltaKind::Added));
            deltas.push(NodeDelta {
                kind: DeltaKind::Added,
                id: nearest_stable_id(head_nodes, hi),
                id_path: h_entry.id_path.clone(),
                source: nearest_source(head_nodes, hi),
                node_kind: h_node.kind.clone(),
                text: text_preview(h_node),
                before: None,
                after: Some(clean_rect(h_node.bounds)),
                max_delta_px: 0.0,
                base_index: None,
                head_index: Some(hi),
            });
        }
    }

    deltas.sort_by(|a, b| {
        (a.kind, &a.id_path, &a.source, a.head_index, a.base_index).cmp(&(
            b.kind,
            &b.id_path,
            &b.source,
            b.head_index,
            b.base_index,
        ))
    });

    (deltas, sig.into_iter().collect())
}

fn index_nodes(nodes: &[TreeNode]) -> Vec<IndexedNode> {
    let mut sibling_counts: BTreeMap<Option<usize>, usize> = BTreeMap::new();
    let mut sibling_id_counts: BTreeMap<(Option<usize>, String), usize> = BTreeMap::new();
    let mut id_paths: Vec<String> = Vec::with_capacity(nodes.len());
    let mut sib_paths: Vec<String> = Vec::with_capacity(nodes.len());
    let mut exact_counts: BTreeMap<(String, String, String, String), usize> = BTreeMap::new();
    let mut file_counts: BTreeMap<(String, String, String, String), usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(nodes.len());

    for (index, node) in nodes.iter().enumerate() {
        let parent = node.parent.map(|p| p as usize).filter(|&p| p < index);
        let sib = *sibling_counts.entry(parent).or_insert(0);
        sibling_counts.insert(parent, sib + 1);

        let parent_id_path = parent.map_or("", |p| id_paths[p].as_str());
        let parent_sib_path = parent.map_or("", |p| sib_paths[p].as_str());

        let (id_path, sib_path) = match node.id.as_deref() {
            Some(raw_id) => {
                let (norm, ephemeral) = normalize_id(raw_id);
                let count = sibling_id_counts.entry((parent, norm.clone())).or_insert(0);
                let occ = *count;
                *count += 1;
                let segment = if occ == 0 {
                    norm
                } else {
                    format!("{norm}~{occ}")
                };
                let next_id_path = if parent_id_path.is_empty() {
                    segment
                } else {
                    format!("{parent_id_path}/{segment}")
                };
                let next_sib_path = if ephemeral {
                    append_sib(parent_sib_path, sib)
                } else {
                    "0".to_string()
                };
                (next_id_path, next_sib_path)
            }
            None => (parent_id_path.to_string(), append_sib(parent_sib_path, sib)),
        };

        let source_full = node.source.clone().unwrap_or_default();
        let source_file = strip_source_line_col(&source_full).to_string();
        let node_kind = node.kind.clone();

        let exact_tuple = (
            id_path.clone(),
            source_full.clone(),
            node_kind.clone(),
            sib_path.clone(),
        );
        let occ_exact = *exact_counts.entry(exact_tuple.clone()).or_insert(0);
        exact_counts.insert(exact_tuple, occ_exact + 1);

        let file_tuple = (
            id_path.clone(),
            source_file.clone(),
            node_kind.clone(),
            sib_path.clone(),
        );
        let occ_file = *file_counts.entry(file_tuple.clone()).or_insert(0);
        file_counts.insert(file_tuple, occ_file + 1);

        id_paths.push(id_path.clone());
        sib_paths.push(sib_path.clone());
        out.push(IndexedNode {
            index,
            id_path,
            source_full,
            source_file,
            node_kind,
            sib_path,
            occ_exact,
            occ_file,
        });
    }

    out
}

fn append_sib(parent_sib: &str, sib: usize) -> String {
    if parent_sib.is_empty() {
        sib.to_string()
    } else {
        format!("{parent_sib}.{sib}")
    }
}

pub fn normalize_id(raw: &str) -> (String, bool) {
    if let Some(rest) = raw.strip_prefix("view-") {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return ("view".to_string(), true);
        }
        if let Some((digits, tail)) = rest.split_once('-')
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && !tail.is_empty()
        {
            return (format!("view-{tail}"), true);
        }
    }
    (raw.to_string(), false)
}

pub fn strip_source_line_col(source: &str) -> &str {
    let Some((before_col, col)) = source.rsplit_once(':') else {
        return source;
    };
    if col.is_empty() || !col.bytes().all(|b| b.is_ascii_digit()) {
        return source;
    }
    let Some((file, line)) = before_col.rsplit_once(':') else {
        return source;
    };
    if line.is_empty() || !line.bytes().all(|b| b.is_ascii_digit()) {
        return source;
    }
    file
}

pub fn max_edge_delta(a: [f32; 4], b: [f32; 4]) -> f32 {
    if a.iter().chain(b.iter()).any(|v| !v.is_finite()) {
        return f32::INFINITY;
    }
    let left = (a[0] - b[0]).abs();
    let top = (a[1] - b[1]).abs();
    let right = ((a[0] + a[2]) - (b[0] + b[2])).abs();
    let bottom = ((a[1] + a[3]) - (b[1] + b[3])).abs();
    left.max(top).max(right).max(bottom)
}

pub fn nearest_stable_id(nodes: &[TreeNode], index: usize) -> Option<String> {
    let mut current = Some(index);
    let mut steps = 0;
    while let Some(at) = current {
        if steps > nodes.len() {
            break;
        }
        steps += 1;
        if let Some(raw) = nodes[at].id.as_deref() {
            let (norm, ephemeral) = normalize_id(raw);
            if !ephemeral {
                return Some(norm);
            }
        }
        current = nodes[at].parent.map(|p| p as usize).filter(|&p| p < at);
    }
    None
}

pub fn nearest_source(nodes: &[TreeNode], index: usize) -> Option<String> {
    let mut current = Some(index);
    let mut steps = 0;
    while let Some(at) = current {
        if steps > nodes.len() {
            break;
        }
        steps += 1;
        if let Some(source) = nodes[at].source.as_ref() {
            return Some(source.clone());
        }
        current = nodes[at].parent.map(|p| p as usize).filter(|&p| p < at);
    }
    None
}

fn text_preview(node: &TreeNode) -> Option<String> {
    let raw = node.text.as_ref()?.text.as_str();
    let mut chars = raw.chars();
    let prefix: String = chars.by_ref().take(TEXT_PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        Some(format!("{prefix}…"))
    } else {
        Some(prefix)
    }
}

fn clean_float(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}

fn clean_rect(rect: [f32; 4]) -> [f32; 4] {
    [
        clean_float(rect[0]),
        clean_float(rect[1]),
        clean_float(rect[2]),
        clean_float(rect[3]),
    ]
}

pub fn canonical_item_hash(item: &TreeItem) -> String {
    let nodes: Vec<Value> = item
        .nodes
        .iter()
        .map(|node| {
            let id = node.id.as_deref().map(|raw| normalize_id(raw).0);
            json!({
                "parent": node.parent,
                "kind": node.kind,
                "id": id,
                "source": node.source,
                "bounds": clean_rect(node.bounds),
                "clip": clean_rect(node.clip),
                "mask": node.mask.map(clean_rect),
                "border": clean_rect(node.border),
                "padding": clean_rect(node.padding),
                "gap": node.gap.map(|g| [clean_float(g[0]), clean_float(g[1])]),
                "flow": node.flow,
                "scroll": node.scroll,
                "interactive": node.interactive,
                "text": node.text.as_ref().map(|t| json!({
                    "text": t.text,
                    "chars": t.chars,
                    "lines": t.lines,
                    "size": clean_float(t.size),
                    "line_height": clean_float(t.line_height),
                    "truncated": t.truncated,
                    "shaped": [clean_float(t.shaped[0]), clean_float(t.shaped[1])],
                })),
                "colors": node.colors,
            })
        })
        .collect();
    let canonical = json!({
        "key": item.key,
        "frame": clean_rect(item.frame),
        "nodes": nodes,
    })
    .to_string();
    sha256_hex(canonical.as_bytes())
}

pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut hex = String::with_capacity(64);
    for word in state {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::{
        COORD_TOLERANCE, DeltaKind, ItemChangeKind, KeyFilter, TreeDump, TreeItem, TreeNode,
        TreeText, canonical_item_hash, diff_trees, max_edge_delta, normalize_id, sha256_hex,
        strip_source_line_col,
    };

    fn node(
        parent: Option<u32>,
        kind: &str,
        id: Option<&str>,
        source: Option<&str>,
        bounds: [f32; 4],
    ) -> TreeNode {
        TreeNode {
            parent,
            kind: kind.to_string(),
            id: id.map(str::to_string),
            source: source.map(str::to_string),
            bounds,
            clip: [0.0, 0.0, 640.0, 640.0],
            mask: None,
            border: [0.0; 4],
            padding: [0.0; 4],
            gap: None,
            flow: "InFlow".to_string(),
            scroll: None,
            interactive: false,
            text: None,
            colors: None,
        }
    }

    fn text_node(parent: u32, body: &str, bounds: [f32; 4]) -> TreeNode {
        TreeNode {
            text: Some(TreeText {
                text: body.to_string(),
                chars: body.chars().filter(|c| !c.is_whitespace()).count(),
                lines: 1,
                size: 13.0,
                line_height: 18.0,
                truncated: false,
                shaped: [bounds[2], bounds[3]],
            }),
            ..node(Some(parent), "Text", None, None, bounds)
        }
    }

    fn item(key: &str, nodes: Vec<TreeNode>) -> TreeItem {
        TreeItem {
            key: key.to_string(),
            frame: [0.0, 0.0, 640.0, 640.0],
            nodes,
            violations: Vec::new(),
        }
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn normalize_id_strips_ephemeral_view_entity_numbers_only() {
        assert_eq!(normalize_id("view-4294967298"), ("view".to_string(), true));
        assert_eq!(
            normalize_id("view-4294967298-body"),
            ("view-body".to_string(), true)
        );
        assert_eq!(
            normalize_id("view-switcher"),
            ("view-switcher".to_string(), false)
        );
        assert_eq!(
            normalize_id("picker-tpl-row-128"),
            ("picker-tpl-row-128".to_string(), false)
        );
    }

    #[test]
    fn strip_source_line_col_keeps_file_path() {
        assert_eq!(
            strip_source_line_col("crates/desk-gpui/src/settings_pane.rs:412:17"),
            "crates/desk-gpui/src/settings_pane.rs"
        );
        assert_eq!(strip_source_line_col("plain.rs"), "plain.rs");
    }

    #[test]
    fn edge_delta_catches_right_and_bottom_edge_drift_above_tolerance() {
        let base = [10.0, 20.0, 100.0, 40.0];
        let within = [10.5, 20.0, 100.0, 40.0];
        assert!(max_edge_delta(base, within) <= COORD_TOLERANCE);

        let right_drift = [10.3, 20.0, 100.3, 40.0];
        assert!(max_edge_delta(base, right_drift) > COORD_TOLERANCE);

        let nan_rect = [f32::NAN, 20.0, 100.0, 40.0];
        assert!(!max_edge_delta(base, nan_rect).is_finite());
    }

    #[test]
    fn padding_shift_marks_only_affected_screen_and_folds_variants() {
        let make_settings = |pad: f32, view_id: &str| {
            vec![
                node(
                    None,
                    "Div",
                    None,
                    Some("crates/desk-gpui/src/gallery/runner.rs:415:25"),
                    [0.0, 0.0, 640.0, 640.0],
                ),
                node(
                    Some(0),
                    "Other",
                    Some(view_id),
                    None,
                    [0.0, 0.0, 640.0, 640.0],
                ),
                node(
                    Some(1),
                    "Div",
                    Some("settings-pane-root"),
                    Some("crates/desk-gpui/src/settings_pane.rs:100:9"),
                    [0.0, 0.0, 640.0, 640.0],
                ),
                text_node(2, "일반 설정", [pad, pad, 120.0, 20.0]),
            ]
        };
        let make_header = |view_id: &str| {
            vec![
                node(
                    None,
                    "Div",
                    None,
                    Some("crates/desk-gpui/src/gallery/runner.rs:415:25"),
                    [0.0, 0.0, 640.0, 640.0],
                ),
                node(
                    Some(0),
                    "Other",
                    Some(view_id),
                    None,
                    [0.0, 0.0, 640.0, 640.0],
                ),
                node(
                    Some(1),
                    "Div",
                    Some("project-tab-chat"),
                    Some("crates/desk-gpui/src/project_header_bar.rs:80:9"),
                    [12.0, 8.0, 80.0, 28.0],
                ),
            ]
        };

        let base = TreeDump {
            items: vec![
                item(
                    "settings.general/typical@900x640/dark",
                    make_settings(16.0, "view-4294967298"),
                ),
                item(
                    "settings.general/typical@900x640/light",
                    make_settings(16.0, "view-4294967299"),
                ),
                item(
                    "settings.general/typical@1440x900/dark",
                    make_settings(16.0, "view-4294967300"),
                ),
                item(
                    "project.header/chat@900x640/dark",
                    make_header("view-4294967301"),
                ),
            ],
        };
        let head = TreeDump {
            items: vec![
                item(
                    "settings.general/typical@900x640/dark",
                    make_settings(24.0, "view-4294967400"),
                ),
                item(
                    "settings.general/typical@900x640/light",
                    make_settings(24.0, "view-4294967401"),
                ),
                item(
                    "settings.general/typical@1440x900/dark",
                    make_settings(24.0, "view-4294967402"),
                ),
                item(
                    "project.header/chat@900x640/dark",
                    make_header("view-4294967403"),
                ),
            ],
        };

        let report = diff_trees(&base, &head, &KeyFilter::default());
        assert_eq!(report.total_items, 4);
        assert_eq!(report.changed_items, 3);
        assert_eq!(report.unchanged_items, 1);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].screen, "settings.general");
        assert_eq!(report.groups[0].status, "바뀜");
        assert_eq!(report.groups[0].variant_count, 3);
        assert_eq!(report.groups[0].label, "3장에서 같은 변화");
        assert_eq!(report.groups[0].deltas.len(), 1);
        assert_eq!(report.groups[0].deltas[0].kind, DeltaKind::Moved);
        assert_eq!(report.groups[0].deltas[0].max_delta_px, 8.0);

        let header = report
            .screens
            .iter()
            .find(|s| s.screen == "project.header")
            .expect("project.header summary");
        assert_eq!(header.status, "같음");
        assert_eq!(header.changed_items, 0);

        let settings = report
            .screens
            .iter()
            .find(|s| s.screen == "settings.general")
            .expect("settings.general summary");
        assert_eq!(settings.status, "바뀜");
        assert_eq!(settings.changed_items, 3);
    }

    #[test]
    fn line_shift_without_coordinate_change_is_not_marked_changed() {
        let base = TreeDump {
            items: vec![item(
                "settings.general/typical@900x640/dark",
                vec![
                    node(
                        None,
                        "Div",
                        None,
                        Some("crates/desk-gpui/src/gallery/runner.rs:415:25"),
                        [0.0, 0.0, 640.0, 640.0],
                    ),
                    node(
                        Some(0),
                        "Div",
                        Some("settings-pane-root"),
                        Some("crates/desk-gpui/src/settings_pane.rs:100:9"),
                        [12.0, 12.0, 600.0, 400.0],
                    ),
                ],
            )],
        };
        let head = TreeDump {
            items: vec![item(
                "settings.general/typical@900x640/dark",
                vec![
                    node(
                        None,
                        "Div",
                        None,
                        Some("crates/desk-gpui/src/gallery/runner.rs:422:25"),
                        [0.0, 0.0, 640.0, 640.0],
                    ),
                    node(
                        Some(0),
                        "Div",
                        Some("settings-pane-root"),
                        Some("crates/desk-gpui/src/settings_pane.rs:108:9"),
                        [12.0, 12.0, 600.0, 400.0],
                    ),
                ],
            )],
        };

        let report = diff_trees(&base, &head, &KeyFilter::default());
        assert_eq!(report.changed_items, 0);
        assert!(report.groups.is_empty());
        assert_eq!(report.screens[0].status, "같음");
    }

    #[test]
    fn added_and_removed_nodes_and_items_mark_screen_changed() {
        let base = TreeDump {
            items: vec![
                item(
                    "settings.general/typical@900x640/dark",
                    vec![
                        node(
                            None,
                            "Div",
                            Some("root"),
                            Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                            [0.0, 0.0, 640.0, 640.0],
                        ),
                        node(
                            Some(0),
                            "Div",
                            Some("old-chip"),
                            Some("crates/desk-gpui/src/settings_pane.rs:20:5"),
                            [10.0, 10.0, 50.0, 20.0],
                        ),
                    ],
                ),
                item(
                    "bots.chat/empty@900x640/dark",
                    vec![node(
                        None,
                        "Div",
                        Some("bots"),
                        None,
                        [0.0, 0.0, 640.0, 640.0],
                    )],
                ),
            ],
        };
        let head = TreeDump {
            items: vec![
                item(
                    "settings.general/typical@900x640/dark",
                    vec![
                        node(
                            None,
                            "Div",
                            Some("root"),
                            Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                            [0.0, 0.0, 640.0, 640.0],
                        ),
                        node(
                            Some(0),
                            "Div",
                            Some("new-chip"),
                            Some("crates/desk-gpui/src/settings_pane.rs:25:5"),
                            [10.0, 10.0, 50.0, 20.0],
                        ),
                    ],
                ),
                item(
                    "project.header/new-state@900x640/dark",
                    vec![node(
                        None,
                        "Div",
                        Some("hdr"),
                        None,
                        [0.0, 0.0, 640.0, 48.0],
                    )],
                ),
            ],
        };

        let report = diff_trees(&base, &head, &KeyFilter::default());
        assert_eq!(report.groups.len(), 3);

        let settings_group = report
            .groups
            .iter()
            .find(|g| g.screen == "settings.general")
            .expect("settings group");
        let kinds: Vec<DeltaKind> = settings_group.deltas.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, vec![DeltaKind::Added, DeltaKind::Removed]);

        let removed_item = report
            .groups
            .iter()
            .find(|g| g.screen == "bots.chat")
            .expect("removed bots.chat group");
        assert_eq!(removed_item.items[0].change_kind, ItemChangeKind::Removed);

        let added_item = report
            .groups
            .iter()
            .find(|g| g.screen == "project.header")
            .expect("added project.header group");
        assert_eq!(added_item.items[0].change_kind, ItemChangeKind::Added);
    }

    #[test]
    fn filter_scopes_baseline_comparison_without_false_removals() {
        let base = TreeDump {
            items: vec![
                item(
                    "settings.general/typical@900x640/dark",
                    vec![node(None, "Div", Some("s"), None, [0.0, 0.0, 640.0, 640.0])],
                ),
                item(
                    "bots.chat/typical@900x640/dark",
                    vec![node(None, "Div", Some("b"), None, [0.0, 0.0, 640.0, 640.0])],
                ),
            ],
        };
        let head = TreeDump {
            items: vec![item(
                "settings.general/typical@900x640/dark",
                vec![node(None, "Div", Some("s"), None, [0.0, 0.0, 640.0, 640.0])],
            )],
        };
        let filter = KeyFilter {
            only: Some("settings.general/*".to_string()),
            viewport: Some((900.0, 640.0)),
            theme: Some("dark".to_string()),
        };

        let report = diff_trees(&base, &head, &filter);
        assert_eq!(report.total_items, 1);
        assert_eq!(report.changed_items, 0);
        assert!(report.groups.is_empty());
    }

    #[test]
    fn canonical_item_hash_ignores_ephemeral_view_ids() {
        let a = item(
            "settings.general/typical@900x640/dark",
            vec![node(
                None,
                "Other",
                Some("view-4294967298"),
                None,
                [0.0, 0.0, 640.0, 640.0],
            )],
        );
        let b = item(
            "settings.general/typical@900x640/dark",
            vec![node(
                None,
                "Other",
                Some("view-4294967999"),
                None,
                [-0.0, 0.0, 640.0, 640.0],
            )],
        );
        assert_eq!(canonical_item_hash(&a), canonical_item_hash(&b));
    }

    #[test]
    fn sibling_ephemeral_views_with_identical_child_ids_do_not_collide_on_single_branch_line_shift()
    {
        let base = TreeDump {
            items: vec![item(
                "settings.general/typical@900x640/dark",
                vec![
                    node(
                        None,
                        "Div",
                        Some("root"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [0.0, 0.0, 640.0, 640.0],
                    ),
                    node(
                        Some(0),
                        "Other",
                        Some("view-4294967298"),
                        None,
                        [0.0, 0.0, 640.0, 60.0],
                    ),
                    node(
                        Some(1),
                        "Div",
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:40:9"),
                        [16.0, 8.0, 300.0, 44.0],
                    ),
                    node(
                        Some(0),
                        "Other",
                        Some("view-4294967299"),
                        None,
                        [0.0, 80.0, 640.0, 60.0],
                    ),
                    node(
                        Some(3),
                        "Div",
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:40:9"),
                        [16.0, 88.0, 300.0, 44.0],
                    ),
                ],
            )],
        };
        let head = TreeDump {
            items: vec![item(
                "settings.general/typical@900x640/dark",
                vec![
                    node(
                        None,
                        "Div",
                        Some("root"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [0.0, 0.0, 640.0, 640.0],
                    ),
                    node(
                        Some(0),
                        "Other",
                        Some("view-4294967400"),
                        None,
                        [0.0, 0.0, 640.0, 60.0],
                    ),
                    node(
                        Some(1),
                        "Div",
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:46:9"),
                        [16.0, 8.0, 300.0, 44.0],
                    ),
                    node(
                        Some(0),
                        "Other",
                        Some("view-4294967401"),
                        None,
                        [0.0, 80.0, 640.0, 60.0],
                    ),
                    node(
                        Some(3),
                        "Div",
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:40:9"),
                        [16.0, 88.0, 300.0, 44.0],
                    ),
                ],
            )],
        };

        let report = diff_trees(&base, &head, &KeyFilter::default());
        assert_eq!(report.changed_items, 0);
        assert!(report.groups.is_empty());
        assert_eq!(report.screens[0].status, "같음");
    }

    #[test]
    fn folded_group_records_per_variant_max_delta_px() {
        let make_tree = |small_x: f32, large_x: f32| TreeDump {
            items: vec![
                item(
                    "settings.general/typical@900x640/dark",
                    vec![node(
                        None,
                        "Div",
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [small_x, 12.0, 200.0, 40.0],
                    )],
                ),
                item(
                    "settings.general/typical@1440x900/dark",
                    vec![node(
                        None,
                        "Div",
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [large_x, 12.0, 200.0, 40.0],
                    )],
                ),
            ],
        };
        let base = make_tree(10.0, 10.0);
        let head = make_tree(14.0, 34.0);

        let report = diff_trees(&base, &head, &KeyFilter::default());
        assert_eq!(report.groups.len(), 1);
        let group = &report.groups[0];
        assert_eq!(group.items.len(), 2);
        let small = group
            .items
            .iter()
            .find(|i| i.key.contains("@900x640/"))
            .expect("900x640 variant");
        let large = group
            .items
            .iter()
            .find(|i| i.key.contains("@1440x900/"))
            .expect("1440x900 variant");
        assert_eq!(small.max_delta_px, 4.0);
        assert_eq!(large.max_delta_px, 24.0);
    }
}
