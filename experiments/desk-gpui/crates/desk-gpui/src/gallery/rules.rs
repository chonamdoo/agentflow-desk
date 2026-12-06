use serde_json::{Value, json};

use super::tree::{Flow, LayoutNode, NodeKind, Rect, ancestors, nearest_id, nearest_source};
use crate::theme::{SPACE_SCALE, TRAFFIC_LIGHT_INSET_PX, space};

pub const TOLERANCE: f32 = 0.5;
pub const INSET_SYMMETRY_TOLERANCE: f32 = 1.5;
const TOKEN_MATCH_TOLERANCE: f32 = 0.01;
const MAX_DIVIDER_THICKNESS: f32 = 2.0;
const FULL_BLEED_VIEWPORT_MIN_HEIGHT: f32 = 120.0;
const MAX_TRAFFIC_LIGHT_HEADER_HEIGHT: f32 = 72.0;
pub const CRUSH_MAX_WIDTH: f32 = 28.0;
pub const CRUSH_MIN_HEIGHT: f32 = 44.0;
pub const CRUSH_MIN_CHARS: usize = 2;
pub const MODAL_INSET: f32 = space::S6U;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    WindowOverflow,
    TextCrush,
    TextClipped,
    SharedInset,
}

pub const RULES: &[Rule] = &[
    Rule::WindowOverflow,
    Rule::TextCrush,
    Rule::TextClipped,
    Rule::SharedInset,
];

impl Rule {
    pub fn code(self) -> &'static str {
        match self {
            Rule::WindowOverflow => "L01",
            Rule::TextCrush => "L02",
            Rule::TextClipped => "L03",
            Rule::SharedInset => "L09",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Rule::WindowOverflow => "window-overflow",
            Rule::TextCrush => "text-crush",
            Rule::TextClipped => "text-clipped",
            Rule::SharedInset => "shared-inset",
        }
    }

    fn evaluate(self, scene: &Scene) -> Vec<Violation> {
        match self {
            Rule::WindowOverflow => window_overflow(scene),
            Rule::TextCrush => text_crush(scene),
            Rule::TextClipped => text_clipped(scene),
            Rule::SharedInset => shared_inset(scene),
        }
    }
}

pub struct Scene<'a> {
    pub nodes: &'a [LayoutNode],
    pub frame: Rect,
    pub modal: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    pub rule: Rule,
    pub node: usize,
    pub over: f32,
    pub allowed: Allowed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Allowed {
    pub x: Option<(f32, f32)>,
    pub y: Option<(f32, f32)>,
}

impl Allowed {
    fn rect(rect: &Rect) -> Allowed {
        Allowed {
            x: Some((rect.x, rect.right())),
            y: Some((rect.y, rect.bottom())),
        }
    }

    fn spans(x: (f32, f32), y: (f32, f32)) -> Allowed {
        let bounded = |(lo, hi): (f32, f32)| (lo.is_finite() && hi.is_finite()).then_some((lo, hi));
        Allowed {
            x: bounded(x),
            y: bounded(y),
        }
    }

    fn describe(&self) -> String {
        let axis = |span: Option<(f32, f32)>| match span {
            Some((lo, hi)) => format!("{lo:.1}..{hi:.1}"),
            None => "unbounded".to_string(),
        };
        format!("x={} y={}", axis(self.x), axis(self.y))
    }

    fn json(&self) -> Value {
        let axis = |span: Option<(f32, f32)>| span.map(|(lo, hi)| json!([lo, hi]));
        json!({ "x": axis(self.x), "y": axis(self.y) })
    }
}

impl Violation {
    pub fn describe(&self, nodes: &[LayoutNode]) -> String {
        let node = &nodes[self.node];
        let label = match node.text.as_ref() {
            Some(text) => format!("{} {:?}", node.kind.name(), text.text),
            None => node.kind.name().to_string(),
        };
        let b = node.bounds;
        format!(
            "{} {} node#{} {label} in #{} {} over={:.1}px (limit {TOLERANCE}) bounds=({:.1},{:.1} {:.1}x{:.1}) allowed {}",
            self.rule.code(),
            self.rule.name(),
            self.node,
            nearest_id(nodes, self.node).unwrap_or("-"),
            nearest_source(nodes, self.node).unwrap_or("-"),
            self.over,
            b.x,
            b.y,
            b.w,
            b.h,
            self.allowed.describe(),
        )
    }

    pub fn json(&self) -> Value {
        json!({
            "rule": self.rule.code(),
            "node": self.node,
            "over": self.over,
            "allowed": self.allowed.json(),
        })
    }
}

pub fn evaluate(rules: &[Rule], scene: &Scene) -> Vec<Violation> {
    rules.iter().flat_map(|rule| rule.evaluate(scene)).collect()
}

fn overflow(inner: &Rect, outer: &Rect) -> f32 {
    [
        outer.x - inner.x,
        inner.right() - outer.right(),
        outer.y - inner.y,
        inner.bottom() - outer.bottom(),
    ]
    .into_iter()
    .fold(0.0, f32::max)
}

fn ancestor_mask(nodes: &[LayoutNode], index: usize) -> Option<Rect> {
    ancestors(nodes, index)
        .filter_map(|at| nodes[at].mask)
        .reduce(|acc, mask| acc.intersect(&mask))
}

fn window_overflow(scene: &Scene) -> Vec<Violation> {
    let nodes = scene.nodes;
    let measured: Vec<Option<(f32, Rect)>> = (0..nodes.len())
        .map(|index| {
            let bounds = nodes[index].bounds;
            if bounds.w <= TOLERANCE || bounds.h <= TOLERANCE {
                return None;
            }
            let visible = match ancestor_mask(nodes, index) {
                Some(mask) => bounds.intersect(&mask),
                None => bounds,
            };
            if visible.w <= 0.0 || visible.h <= 0.0 {
                return None;
            }
            let limit = if scene.modal == Some(index) {
                scene.frame.inset(MODAL_INSET)
            } else {
                scene.frame
            };
            Some((overflow(&visible, &limit), limit))
        })
        .collect();
    let overflows = |index: usize| measured[index].is_some_and(|(over, _)| over > TOLERANCE);
    (0..nodes.len())
        .filter(|index| overflows(*index))
        .filter(|index| !nodes[*index].parent_index().is_some_and(overflows))
        .filter_map(|index| {
            measured[index].map(|(over, limit)| Violation {
                rule: Rule::WindowOverflow,
                node: index,
                over,
                allowed: Allowed::rect(&limit),
            })
        })
        .collect()
}

fn text_crush(scene: &Scene) -> Vec<Violation> {
    scene
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind == NodeKind::Text)
        .filter(|(_, node)| {
            node.text
                .as_ref()
                .is_some_and(|text| text.chars >= CRUSH_MIN_CHARS)
        })
        .filter(|(_, node)| node.bounds.w < CRUSH_MAX_WIDTH && node.bounds.h > CRUSH_MIN_HEIGHT)
        .map(|(index, node)| Violation {
            rule: Rule::TextCrush,
            node: index,
            over: CRUSH_MAX_WIDTH - node.bounds.w,
            allowed: Allowed::rect(&Rect {
                x: node.bounds.x,
                y: node.bounds.y,
                w: CRUSH_MAX_WIDTH,
                h: CRUSH_MIN_HEIGHT,
            }),
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

impl Axis {
    fn span(self, rect: &Rect) -> (f32, f32) {
        match self {
            Axis::X => (rect.x, rect.right()),
            Axis::Y => (rect.y, rect.bottom()),
        }
    }

    fn scrolls(self, node: &LayoutNode) -> bool {
        match self {
            Axis::X => node.scrolls_x(),
            Axis::Y => node.scrolls_y(),
        }
    }
}

fn local_clip(scene: &Scene, index: usize, axis: Axis) -> (f32, f32) {
    let nodes = scene.nodes;
    let mut span = (f32::NEG_INFINITY, f32::INFINITY);
    let mut inside_scroll = false;
    for at in ancestors(nodes, index) {
        if axis.scrolls(&nodes[at]) {
            inside_scroll = true;
            break;
        }
        if let Some(mask) = nodes[at].mask {
            let (lo, hi) = axis.span(&mask);
            span = (span.0.max(lo), span.1.min(hi));
        }
    }
    if !inside_scroll {
        let (lo, hi) = axis.span(&scene.frame);
        span = (span.0.max(lo), span.1.min(hi));
    }
    span
}

fn painted_extent(node: &LayoutNode) -> Rect {
    let bounds = node.bounds;
    match node.text.as_ref() {
        Some(text) => Rect {
            w: bounds.w.max(text.width),
            h: bounds.h.max(text.height),
            ..bounds
        },
        None => bounds,
    }
}

fn text_clipped(scene: &Scene) -> Vec<Violation> {
    scene
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind == NodeKind::Text)
        .filter(|(_, node)| node.text.as_ref().is_some_and(|text| !text.truncated))
        .filter_map(|(index, node)| {
            let (x_lo, x_hi) = local_clip(scene, index, Axis::X);
            let (y_lo, y_hi) = local_clip(scene, index, Axis::Y);
            let painted = painted_extent(node);
            let (bx_lo, bx_hi) = Axis::X.span(&painted);
            let (by_lo, by_hi) = Axis::Y.span(&painted);
            let over = [x_lo - bx_lo, bx_hi - x_hi, y_lo - by_lo, by_hi - y_hi]
                .into_iter()
                .fold(0.0, f32::max);
            (over > TOLERANCE).then(|| Violation {
                rule: Rule::TextClipped,
                node: index,
                over,
                allowed: Allowed::spans((x_lo, x_hi), (y_lo, y_hi)),
            })
        })
        .collect()
}

fn is_space_token(value: f32) -> bool {
    SPACE_SCALE
        .iter()
        .any(|step| (value - *step).abs() <= TOKEN_MATCH_TOLERANCE)
}

fn is_decorative_divider(nodes: &[LayoutNode], children: &[Vec<usize>], idx: usize) -> bool {
    let root = &nodes[idx];
    if root.bounds.h <= TOLERANCE
        || root.bounds.h > MAX_DIVIDER_THICKNESS + TOLERANCE
        || root.bounds.w <= root.bounds.h
    {
        return false;
    }
    let mut stack = vec![idx];
    while let Some(cur) = stack.pop() {
        let node = &nodes[cur];
        if node.interactive
            || matches!(
                node.kind,
                NodeKind::Text
                    | NodeKind::Other
                    | NodeKind::Image
                    | NodeKind::Svg
                    | NodeKind::Canvas
            )
        {
            return false;
        }
        for &kid in &children[cur] {
            stack.push(kid);
        }
    }
    true
}

fn is_traffic_light_header(node: &LayoutNode, frame: &Rect) -> bool {
    TRAFFIC_LIGHT_INSET_PX > 0.0
        && node.bounds.y <= frame.y + TOLERANCE
        && node.bounds.x <= frame.x + TOLERANCE
        && node.bounds.h <= MAX_TRAFFIC_LIGHT_HEADER_HEIGHT + TOLERANCE
        && node.padding.left >= TRAFFIC_LIGHT_INSET_PX
        && node.padding.left > node.padding.right + TOLERANCE
}

fn is_split_pane_row(
    nodes: &[LayoutNode],
    children: &[Vec<usize>],
    container: &LayoutNode,
    idx: usize,
) -> bool {
    let container_unpadded =
        container.padding.left <= TOLERANCE && container.padding.right <= TOLERANCE;
    if !container_unpadded {
        return false;
    }
    let c_left = container.bounds.x + container.border.left;
    let c_right = container.bounds.right() - container.border.right;
    let node = &nodes[idx];
    if node.kind != NodeKind::Div
        || node.padding.left > TOLERANCE
        || node.border.left > TOLERANCE
        || node.bounds.x > c_left + TOLERANCE
        || node.bounds.right() < c_right - TOLERANCE
        || node.bounds.h < FULL_BLEED_VIEWPORT_MIN_HEIGHT
    {
        return false;
    }
    let cols: Vec<usize> = children[idx]
        .iter()
        .copied()
        .filter(|&c| {
            let n = &nodes[c];
            n.flow == Flow::InFlow && n.bounds.w > TOLERANCE && n.bounds.h > TOLERANCE
        })
        .collect();
    if cols.len() < 2 {
        return false;
    }
    let abutting = cols
        .windows(2)
        .all(|pair| (nodes[pair[1]].bounds.x - nodes[pair[0]].bounds.right()).abs() <= TOLERANCE);
    if !abutting {
        return false;
    }
    let full_height_panes = cols
        .iter()
        .filter(|&&c| {
            let n = &nodes[c];
            n.kind == NodeKind::Div
                && !n.interactive
                && n.bounds.h >= node.bounds.h - TOLERANCE
                && (children[c].len() >= 2 || n.scroll.is_some())
        })
        .count();
    let has_pane_divider_or_scroll = cols.iter().any(|&c| {
        let n = &nodes[c];
        let b = n.border;
        let vertical_edge_only =
            ((b.right > 0.0) ^ (b.left > 0.0)) && b.top <= TOLERANCE && b.bottom <= TOLERANCE;
        vertical_edge_only || n.scroll.is_some()
    });
    full_height_panes >= 2 && has_pane_divider_or_scroll
}

fn is_full_bleed_bordered_pane(
    nodes: &[LayoutNode],
    children: &[Vec<usize>],
    container: &LayoutNode,
    idx: usize,
) -> bool {
    let container_unpadded =
        container.padding.left <= TOLERANCE && container.padding.right <= TOLERANCE;
    if !container_unpadded {
        return false;
    }
    let c_left = container.bounds.x + container.border.left;
    let c_right = container.bounds.right() - container.border.right;
    let mut cur = idx;
    loop {
        let node = &nodes[cur];
        if node.bounds.x > c_left + TOLERANCE
            || node.bounds.right() < c_right - TOLERANCE
            || node.bounds.h < FULL_BLEED_VIEWPORT_MIN_HEIGHT
        {
            return false;
        }
        if node.border.left > 0.0 && node.padding.left <= TOLERANCE {
            return children[cur].len() >= 2
                && children[cur].iter().any(|&k| nodes[k].scroll.is_some());
        }
        if node.padding.left > TOLERANCE || node.kind != NodeKind::Div {
            return false;
        }
        let inflow_kids: Vec<usize> = children[cur]
            .iter()
            .copied()
            .filter(|&k| {
                let n = &nodes[k];
                n.flow == Flow::InFlow && n.bounds.w > TOLERANCE && n.bounds.h > TOLERANCE
            })
            .collect();
        if inflow_kids.len() != 1 {
            return false;
        }
        cur = inflow_kids[0];
    }
}

fn scan_direct_text_bgs(
    nodes: &[LayoutNode],
    children: &[Vec<usize>],
    root: usize,
    skip_root_padded: bool,
    mut on_bg: impl FnMut(u32) -> bool,
) {
    let mut stack = vec![root];
    while let Some(cur) = stack.pop() {
        let node = &nodes[cur];
        if cur != root && node.flow != Flow::InFlow {
            continue;
        }
        if node.bounds.w <= TOLERANCE || node.bounds.h <= TOLERANCE {
            continue;
        }
        if (cur != root && (node.border.left > 0.0 || node.interactive || node.padding.left > 0.0))
            || (skip_root_padded && node.padding.left > 0.0)
        {
            continue;
        }
        if node.kind == NodeKind::Text {
            if let Some((_, bg)) = node.colors
                && on_bg(bg)
            {
                return;
            }
            continue;
        }
        for &kid in children[cur].iter().rev() {
            stack.push(kid);
        }
    }
}

fn first_text_bg(nodes: &[LayoutNode], children: &[Vec<usize>], root: usize) -> Option<u32> {
    let mut found = None;
    scan_direct_text_bgs(nodes, children, root, true, |bg| {
        found = Some(bg);
        true
    });
    found
}

fn is_filled_card(
    nodes: &[LayoutNode],
    children: &[Vec<usize>],
    root: usize,
    container_bg: u32,
) -> bool {
    let mut has_diff_bg = false;
    let mut saw_container_bg = false;
    scan_direct_text_bgs(nodes, children, root, false, |bg| {
        if bg == container_bg {
            saw_container_bg = true;
            return true;
        }
        has_diff_bg = true;
        false
    });
    has_diff_bg && !saw_container_bg
}

fn first_content_node(
    nodes: &[LayoutNode],
    children: &[Vec<usize>],
    container: &LayoutNode,
    root: usize,
    container_bg: Option<u32>,
) -> Option<usize> {
    let container_unpadded =
        container.padding.left <= TOLERANCE && container.padding.right <= TOLERANCE;
    let c_left = container.bounds.x + container.border.left;
    let c_right = container.bounds.right() - container.border.right;
    let inner_left = c_left + container.padding.left;
    let inner_right = c_right - container.padding.right;
    let mut best: Option<(f32, f32, usize)> = None;
    let mut stack = vec![root];
    while let Some(cur) = stack.pop() {
        let node = &nodes[cur];
        if cur != root && node.flow != Flow::InFlow {
            continue;
        }
        if node.bounds.w <= TOLERANCE || node.bounds.h <= TOLERANCE {
            continue;
        }
        let kids = &children[cur];
        if node.kind == NodeKind::Other
            && node.border.left <= TOLERANCE
            && node.bounds.x <= c_left + TOLERANCE
            && node.bounds.right() >= c_right - TOLERANCE
            && node.bounds.h >= FULL_BLEED_VIEWPORT_MIN_HEIGHT
        {
            continue;
        }
        let is_media = matches!(
            node.kind,
            NodeKind::Text | NodeKind::Svg | NodeKind::Image | NodeKind::Canvas
        );
        let is_leaf_other = node.kind == NodeKind::Other && kids.is_empty();
        let has_left_border = node.border.left > 0.0;
        let only_out_of_flow_kids =
            !kids.is_empty() && kids.iter().all(|&k| nodes[k].flow != Flow::InFlow);
        let is_full_bleed = container_unpadded
            && node.bounds.x <= c_left + TOLERANCE
            && node.bounds.right() >= c_right - TOLERANCE
            && !kids.is_empty()
            && !only_out_of_flow_kids;
        let is_full_bleed_strip = is_full_bleed
            && node.border.left <= TOLERANCE
            && node.border.right <= TOLERANCE
            && node.padding.left > TOLERANCE;
        let is_full_width_padded_row = node.padding.left > TOLERANCE
            && node.bounds.x <= inner_left + TOLERANCE
            && node.bounds.right() >= inner_right - TOLERANCE
            && !kids.is_empty()
            && !only_out_of_flow_kids;
        let is_filled = container_bg.is_some_and(|c_bg| is_filled_card(nodes, children, cur, c_bg));
        let is_interactive_box = node.interactive
            && !is_full_bleed_strip
            && (node.border.left > 0.0
                || kids.is_empty()
                || only_out_of_flow_kids
                || is_filled
                || !(is_full_bleed || is_full_width_padded_row));
        let is_filled_card_box = node.padding.left > 0.0 && !is_full_bleed_strip && is_filled;
        if is_media
            || is_interactive_box
            || is_leaf_other
            || has_left_border
            || only_out_of_flow_kids
            || is_filled_card_box
        {
            let (x, y) = (node.bounds.x, node.bounds.y);
            let earlier = match best {
                None => true,
                Some((bx, by, _)) => {
                    x < bx - TOKEN_MATCH_TOLERANCE
                        || ((x - bx).abs() <= TOKEN_MATCH_TOLERANCE && y < by)
                }
            };
            if earlier {
                best = Some((x, y, cur));
            }
            continue;
        }
        for &kid in kids.iter().rev() {
            stack.push(kid);
        }
    }
    best.map(|(_, _, idx)| idx)
}

fn is_centered_or_right_aligned(
    nodes: &[LayoutNode],
    children: &[Vec<usize>],
    container_idx: usize,
    child_idx: usize,
    content_idx: usize,
) -> bool {
    let container = &nodes[container_idx];
    let inner_left = container.bounds.x + container.border.left + container.padding.left;
    let inner_right = container.bounds.right() - container.border.right - container.padding.right;
    let cb = nodes[child_idx].bounds;
    let left_margin = cb.x - inner_left;
    let right_margin = inner_right - cb.right();
    if (left_margin - right_margin).abs() <= INSET_SYMMETRY_TOLERANCE && left_margin > 1.0 {
        return true;
    }
    if left_margin > right_margin + INSET_SYMMETRY_TOLERANCE
        && (right_margin <= INSET_SYMMETRY_TOLERANCE
            || (left_margin > (inner_right - inner_left).max(0.0) * 0.5
                && is_space_token(right_margin)))
    {
        return true;
    }
    let mut cur = content_idx;
    while cur != child_idx {
        let Some(parent_idx) = nodes[cur].parent_index() else {
            break;
        };
        let parent = &nodes[parent_idx];
        let p_left = parent.bounds.x + parent.border.left + parent.padding.left;
        let p_right = parent.bounds.right() - parent.border.right - parent.padding.right;
        let (min_x, max_right) = children[parent_idx]
            .iter()
            .copied()
            .filter(|&sib| {
                let n = &nodes[sib];
                n.flow == Flow::InFlow && n.bounds.w > TOLERANCE && n.bounds.h > TOLERANCE
            })
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), sib| {
                let b = nodes[sib].bounds;
                (lo.min(b.x), hi.max(b.right()))
            });
        let (span_left, span_right) = if min_x.is_finite() {
            (min_x, max_right)
        } else {
            let b = nodes[cur].bounds;
            (b.x, b.right())
        };
        let lm = span_left - p_left;
        let rm = p_right - span_right;
        if (lm - rm).abs() <= INSET_SYMMETRY_TOLERANCE && lm > 1.0 {
            return true;
        }
        if lm > rm + INSET_SYMMETRY_TOLERANCE && rm <= INSET_SYMMETRY_TOLERANCE {
            return true;
        }
        cur = parent_idx;
    }
    false
}

fn shared_inset(scene: &Scene) -> Vec<Violation> {
    let nodes = scene.nodes;
    let mut children = vec![Vec::new(); nodes.len()];
    for (idx, node) in nodes.iter().enumerate() {
        if let Some(parent) = node.parent_index() {
            children[parent].push(idx);
        }
    }
    let mut violations = Vec::new();
    for (container_idx, container) in nodes.iter().enumerate() {
        if container.kind != NodeKind::Div {
            continue;
        }
        let inflow: Vec<usize> = children[container_idx]
            .iter()
            .copied()
            .filter(|&c| {
                let n = &nodes[c];
                n.flow == Flow::InFlow && n.bounds.w > TOLERANCE && n.bounds.h > TOLERANCE
            })
            .collect();
        if inflow.len() < 2 {
            continue;
        }
        let vertically_stacked = inflow
            .windows(2)
            .all(|pair| nodes[pair[1]].bounds.y >= nodes[pair[0]].bounds.bottom() - TOLERANCE);
        if !vertically_stacked {
            continue;
        }
        let inner_left = container.bounds.x + container.border.left;
        let container_bg = inflow
            .iter()
            .filter(|&&c| !is_decorative_divider(nodes, &children, c))
            .find_map(|&c| first_text_bg(nodes, &children, c));
        let mut measured: Vec<(usize, f32, bool, bool)> = Vec::new();
        for &child_idx in &inflow {
            let child = &nodes[child_idx];
            if is_decorative_divider(nodes, &children, child_idx)
                || is_traffic_light_header(child, &scene.frame)
                || is_split_pane_row(nodes, &children, container, child_idx)
                || is_full_bleed_bordered_pane(nodes, &children, container, child_idx)
            {
                continue;
            }
            let Some(content_idx) =
                first_content_node(nodes, &children, container, child_idx, container_bg)
            else {
                continue;
            };
            if is_centered_or_right_aligned(nodes, &children, container_idx, child_idx, content_idx)
            {
                continue;
            }
            let inset = nodes[content_idx].bounds.x - inner_left;
            let standard = nodes[content_idx].kind != NodeKind::Other;
            let left_indented = child.padding.left > 0.0 && child.padding.right <= TOLERANCE;
            measured.push((child_idx, inset, standard, left_indented));
        }
        if measured.len() < 2 {
            continue;
        }
        let (min_inset, max_inset) = measured.iter().fold(
            (f32::INFINITY, f32::NEG_INFINITY),
            |(lo, hi), &(_, v, _, _)| (lo.min(v), hi.max(v)),
        );
        if max_inset - min_inset <= TOLERANCE {
            continue;
        }
        let expected = measured
            .iter()
            .enumerate()
            .max_by_key(|&(idx, &(_, inset, _, left_indented))| {
                let count = measured
                    .iter()
                    .filter(|&&(_, other, _, _)| (other - inset).abs() <= TOLERANCE)
                    .count();
                let matches_pad = usize::from(
                    container.padding.left > 0.0
                        && (inset - container.padding.left).abs() <= TOLERANCE,
                );
                let unindented = usize::from(!left_indented);
                let standard_count = measured
                    .iter()
                    .filter(|&&(_, other, std_kind, _)| {
                        std_kind && (other - inset).abs() <= TOLERANCE
                    })
                    .count();
                (
                    unindented,
                    count,
                    matches_pad,
                    standard_count,
                    usize::MAX - idx,
                )
            })
            .map(|(_, &(_, inset, _, _))| inset)
            .unwrap_or(min_inset);
        let expected_x = inner_left + expected;
        let container_y = (container.bounds.y, container.bounds.bottom());
        for &(child_idx, inset, _, left_indented) in &measured {
            if left_indented && inset > expected + TOLERANCE && is_space_token(inset - expected) {
                continue;
            }
            let over = (inset - expected).abs();
            if over > TOLERANCE {
                violations.push(Violation {
                    rule: Rule::SharedInset,
                    node: child_idx,
                    over,
                    allowed: Allowed::spans((expected_x, expected_x), container_y),
                });
            }
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::{
        CRUSH_MAX_WIDTH, CRUSH_MIN_HEIGHT, MODAL_INSET, RULES, Rule, Scene, TOLERANCE, evaluate,
        is_decorative_divider, is_traffic_light_header,
    };
    use crate::gallery::tree::{Edges, Flow, LayoutNode, NodeKind, Rect, ScrollInfo, TextInfo};
    use crate::theme::space;

    const FRAME: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 640.0,
        h: 640.0,
    };

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    fn div(parent: Option<u32>, bounds: Rect) -> LayoutNode {
        LayoutNode {
            parent,
            kind: NodeKind::Div,
            id: None,
            source: None,
            bounds,
            clip: FRAME,
            mask: None,
            border: Edges::default(),
            padding: Edges::default(),
            gap: None,
            flow: Flow::InFlow,
            scroll: None,
            interactive: false,
            text: None,
            colors: None,
        }
    }

    fn text(parent: u32, bounds: Rect, body: &str, truncated: bool) -> LayoutNode {
        LayoutNode {
            kind: NodeKind::Text,
            text: Some(TextInfo {
                text: body.to_string(),
                chars: body.chars().filter(|c| !c.is_whitespace()).count(),
                lines: 1,
                size: 14.0,
                line_height: 20.0,
                truncated,
                width: bounds.w,
                height: bounds.h,
            }),
            ..div(Some(parent), bounds)
        }
    }

    fn masked(node: LayoutNode) -> LayoutNode {
        LayoutNode {
            mask: Some(node.bounds),
            ..node
        }
    }

    fn scrolling(node: LayoutNode, x: bool, y: bool) -> LayoutNode {
        LayoutNode {
            scroll: Some(ScrollInfo { x, y }),
            ..masked(node)
        }
    }

    fn found(nodes: &[LayoutNode], modal: Option<usize>) -> Vec<(Rule, usize)> {
        evaluate(
            RULES,
            &Scene {
                nodes,
                frame: FRAME,
                modal,
            },
        )
        .into_iter()
        .map(|violation| (violation.rule, violation.node))
        .collect()
    }

    #[test]
    fn rule_codes_are_unique_and_ordered() {
        let codes: Vec<&str> = RULES.iter().map(|rule| rule.code()).collect();
        assert_eq!(codes, ["L01", "L02", "L03", "L09"]);
    }

    #[test]
    fn node_past_the_frame_overflows_once_at_the_outermost_node() {
        let nodes = [
            div(None, FRAME),
            div(Some(0), rect(600.0, 10.0, 80.0, 20.0)),
            div(Some(1), rect(610.0, 10.0, 60.0, 20.0)),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::WindowOverflow, 1)]);
    }

    #[test]
    fn overflow_within_tolerance_and_zero_size_nodes_pass() {
        let nodes = [
            div(None, FRAME),
            div(Some(0), rect(600.0, 10.0, 40.0 + TOLERANCE, 20.0)),
            div(Some(0), rect(700.0, 10.0, 0.0, 20.0)),
        ];
        assert!(found(&nodes, None).is_empty());
    }

    #[test]
    fn content_clipped_by_an_ancestor_inside_the_frame_does_not_overflow_the_window() {
        let nodes = [
            div(None, FRAME),
            scrolling(div(Some(0), rect(0.0, 0.0, 640.0, 300.0)), false, true),
            div(Some(1), rect(0.0, 280.0, 640.0, 900.0)),
        ];
        assert!(found(&nodes, None).is_empty());
    }

    #[test]
    fn modal_card_must_stay_inside_the_inset_box() {
        let inside = rect(MODAL_INSET, MODAL_INSET, 200.0, 200.0);
        let edge = rect(MODAL_INSET / 2.0, MODAL_INSET, 200.0, 200.0);
        let fits = [div(None, FRAME), div(Some(0), FRAME), div(Some(1), inside)];
        let touches = [div(None, FRAME), div(Some(0), FRAME), div(Some(1), edge)];
        assert!(found(&fits, Some(2)).is_empty());
        assert_eq!(found(&touches, Some(2)), vec![(Rule::WindowOverflow, 2)]);
        assert!(found(&touches, None).is_empty());
    }

    #[test]
    fn narrow_tall_text_is_crushed() {
        let crushed = rect(0.0, 0.0, CRUSH_MAX_WIDTH - 8.0, CRUSH_MIN_HEIGHT + 60.0);
        let nodes = [div(None, FRAME), text(0, crushed, "프로젝트 제거", false)];
        assert_eq!(found(&nodes, None), vec![(Rule::TextCrush, 1)]);
    }

    #[test]
    fn single_glyph_or_short_or_wide_text_is_not_crushed() {
        let narrow_tall = rect(0.0, 0.0, CRUSH_MAX_WIDTH - 8.0, CRUSH_MIN_HEIGHT + 60.0);
        let narrow_short = rect(0.0, 0.0, CRUSH_MAX_WIDTH - 8.0, CRUSH_MIN_HEIGHT);
        let wide_tall = rect(0.0, 0.0, CRUSH_MAX_WIDTH, CRUSH_MIN_HEIGHT + 60.0);
        let nodes = [
            div(None, FRAME),
            text(0, narrow_tall, "제 ", false),
            text(0, narrow_short, "프로젝트", false),
            text(0, wide_tall, "프로젝트", false),
        ];
        assert!(found(&nodes, None).is_empty());
    }

    #[test]
    fn text_past_an_ancestor_clip_is_clipped() {
        let nodes = [
            div(None, FRAME),
            masked(div(Some(0), rect(0.0, 0.0, 72.0, 20.0))),
            div(Some(1), rect(0.0, 0.0, 72.0, 20.0)),
            text(2, rect(0.0, 0.0, 135.0, 20.0), "프로젝트 제거 확인", false),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::TextClipped, 3)]);
    }

    #[test]
    fn shaped_text_wider_than_its_clamped_box_is_clipped() {
        let clamped = rect(22.0, 0.0, 124.0, 16.0);
        let mut branch = text(1, clamped, "feature/very-long-branch-name", false);
        if let Some(info) = branch.text.as_mut() {
            info.width = 290.0;
        }
        let nodes = [
            div(None, FRAME),
            masked(div(Some(0), rect(15.0, 0.0, 138.0, 21.0))),
            branch,
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::TextClipped, 2)]);
    }

    #[test]
    fn violation_json_reports_bounded_axes_and_null_for_unbounded() {
        let nodes = [
            div(None, FRAME),
            scrolling(div(Some(0), rect(0.0, 0.0, 640.0, 300.0)), false, true),
            masked(div(Some(1), rect(0.0, 0.0, 100.0, 1000.0))),
            text(
                2,
                rect(0.0, 100.0, 300.0, 20.0),
                "가로로 넘치는 메시지",
                false,
            ),
        ];
        let violations = evaluate(
            &[Rule::TextClipped],
            &Scene {
                nodes: &nodes,
                frame: FRAME,
                modal: None,
            },
        );
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].json()["allowed"],
            serde_json::json!({ "x": [0.0, 100.0], "y": [0.0, 1000.0] })
        );
        let free = [
            div(None, FRAME),
            scrolling(div(Some(0), rect(0.0, 0.0, 640.0, 300.0)), true, true),
            text(1, rect(0.0, 100.0, 300.0, 20.0), "스크롤 안 글자", false),
        ];
        let mut wide = free.clone();
        if let Some(info) = wide[2].text.as_mut() {
            info.width = 900.0;
        }
        assert!(found(&wide, None).is_empty());
        let allowed = super::Allowed::spans((f32::NEG_INFINITY, f32::INFINITY), (0.0, 300.0));
        assert_eq!(
            allowed.json(),
            serde_json::json!({ "x": null, "y": [0.0, 300.0] })
        );
    }

    #[test]
    fn truncated_text_is_exempt_from_clipping() {
        let nodes = [
            div(None, FRAME),
            masked(div(Some(0), rect(0.0, 0.0, 72.0, 20.0))),
            text(1, rect(0.0, 0.0, 135.0, 20.0), "프로젝트 제거 확인", true),
        ];
        assert!(found(&nodes, None).is_empty());
    }

    #[test]
    fn text_scrolled_along_an_axis_is_exempt_only_on_that_axis() {
        let below_fold = rect(0.0, 900.0, 100.0, 20.0);
        let too_wide = rect(0.0, 100.0, 700.0, 20.0);
        let nodes = [
            div(None, FRAME),
            scrolling(div(Some(0), rect(0.0, 0.0, 640.0, 300.0)), false, true),
            div(Some(1), rect(0.0, 0.0, 640.0, 1000.0)),
            text(2, below_fold, "아래쪽 메시지", false),
            text(2, too_wide, "가로로 넘치는 메시지", false),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::TextClipped, 4)]);
    }

    #[test]
    fn clips_between_text_and_its_scroll_container_still_apply() {
        let nodes = [
            div(None, FRAME),
            scrolling(div(Some(0), rect(0.0, 0.0, 640.0, 300.0)), false, true),
            masked(div(Some(1), rect(0.0, 500.0, 640.0, 20.0))),
            text(2, rect(0.0, 500.0, 100.0, 40.0), "카드 안 글자", false),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::TextClipped, 3)]);
    }

    #[test]
    fn text_past_the_frame_without_any_mask_is_clipped() {
        let nodes = [
            div(None, FRAME),
            text(0, rect(600.0, 0.0, 100.0, 20.0), "오른쪽 끝", false),
        ];
        assert_eq!(
            found(&nodes, None),
            vec![(Rule::WindowOverflow, 1), (Rule::TextClipped, 1)]
        );
    }

    fn custom_other(parent: u32, bounds: Rect) -> LayoutNode {
        LayoutNode {
            kind: NodeKind::Other,
            ..div(Some(parent), bounds)
        }
    }

    fn interactive_div(parent: Option<u32>, bounds: Rect) -> LayoutNode {
        LayoutNode {
            interactive: true,
            ..div(parent, bounds)
        }
    }

    #[test]
    fn shared_inset_catches_input_box_inset_mismatch_and_unsent_sibling_drift() {
        let mut card = div(Some(0), rect(24.0, 400.0, 592.0, 160.0));
        card.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        let mut unsent = div(Some(1), rect(25.0, 401.0, 590.0, 40.0));
        unsent.padding = Edges {
            top: 2.5,
            right: 1.0,
            bottom: 0.0,
            left: 1.0,
        };
        let mut input_wrap = div(Some(1), rect(25.0, 441.0, 590.0, 60.0));
        input_wrap.padding = Edges {
            top: 12.0,
            right: 14.0,
            bottom: 4.0,
            left: 14.0,
        };
        let mut actions_wrap = div(Some(1), rect(25.0, 501.0, 590.0, 50.0));
        actions_wrap.padding = Edges {
            top: 6.0,
            right: 14.0,
            bottom: 12.0,
            left: 14.0,
        };
        let nodes = [
            div(None, FRAME),
            card,
            unsent,
            text(2, rect(26.0, 403.5, 120.0, 18.0), "이전 초안", false),
            input_wrap,
            custom_other(4, rect(39.0, 453.0, 562.0, 40.0)),
            actions_wrap,
            interactive_div(Some(6), rect(39.0, 510.0, 90.0, 26.0)),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::SharedInset, 2)]);

        let mut two_row_card = div(Some(0), rect(24.0, 400.0, 592.0, 110.0));
        two_row_card.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        let mut ignored_input = div(Some(1), rect(25.0, 401.0, 590.0, 44.0));
        ignored_input.padding = Edges {
            top: 4.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        };
        let mut toolbar = div(Some(1), rect(25.0, 445.0, 590.0, 50.0));
        toolbar.padding = Edges {
            top: 6.0,
            right: 14.0,
            bottom: 12.0,
            left: 14.0,
        };
        let two_row_nodes = [
            div(None, FRAME),
            two_row_card,
            ignored_input,
            custom_other(2, rect(29.0, 405.0, 582.0, 40.0)),
            toolbar,
            interactive_div(Some(4), rect(39.0, 454.0, 90.0, 26.0)),
        ];
        assert_eq!(found(&two_row_nodes, None), vec![(Rule::SharedInset, 2)]);
    }

    #[test]
    fn shared_inset_exempts_centered_right_aligned_and_indented_children() {
        let container = div(Some(0), rect(0.0, 0.0, 600.0, 300.0));
        let mut row0 = div(Some(1), rect(0.0, 0.0, 600.0, 30.0));
        row0.padding = Edges {
            top: 4.0,
            right: 14.0,
            bottom: 4.0,
            left: 14.0,
        };
        let mut row_indent = div(Some(1), rect(0.0, 30.0, 600.0, 30.0));
        row_indent.padding = Edges {
            top: 4.0,
            right: 0.0,
            bottom: 4.0,
            left: space::S4U,
        };
        let row_centered = div(Some(1), rect(200.0, 60.0, 200.0, 30.0));
        let row_right = div(Some(1), rect(486.0, 90.0, 100.0, 30.0));
        let mut row_last = div(Some(1), rect(0.0, 120.0, 600.0, 30.0));
        row_last.padding = Edges {
            top: 4.0,
            right: 14.0,
            bottom: 4.0,
            left: 14.0,
        };
        let nodes = [
            div(None, FRAME),
            container,
            row0,
            text(2, rect(14.0, 4.0, 100.0, 20.0), "제목", false),
            row_indent,
            text(4, rect(16.0, 34.0, 100.0, 20.0), "들여쓰기", false),
            row_centered,
            text(6, rect(220.0, 64.0, 160.0, 20.0), "가운데", false),
            row_right,
            interactive_div(Some(8), rect(486.0, 94.0, 100.0, 20.0)),
            row_last,
            custom_other(10, rect(14.0, 124.0, 572.0, 20.0)),
        ];
        assert!(found(&nodes, None).is_empty());
    }

    #[test]
    fn shared_inset_flags_mismatch_inside_symmetrically_padded_container_and_exempts_multi_button_justify_end()
     {
        let mut padded = div(Some(0), rect(0.0, 0.0, 600.0, 240.0));
        padded.padding = Edges {
            top: 16.0,
            right: 16.0,
            bottom: 16.0,
            left: 16.0,
        };
        let row0 = div(Some(1), rect(16.0, 16.0, 568.0, 30.0));
        let mut row_bad = div(Some(1), rect(16.0, 46.0, 568.0, 30.0));
        row_bad.padding = Edges {
            top: 4.0,
            right: 4.0,
            bottom: 4.0,
            left: 4.0,
        };
        let row2 = div(Some(1), rect(16.0, 76.0, 568.0, 30.0));
        let footer = div(Some(1), rect(16.0, 106.0, 568.0, 36.0));
        let nodes = [
            div(None, FRAME),
            padded,
            row0,
            text(2, rect(16.0, 20.0, 120.0, 20.0), "제목", false),
            row_bad,
            text(4, rect(20.0, 50.0, 120.0, 20.0), "어긋난 행", false),
            row2,
            text(6, rect(16.0, 80.0, 120.0, 20.0), "본문", false),
            footer,
            interactive_div(Some(8), rect(400.0, 110.0, 80.0, 28.0)),
            interactive_div(Some(8), rect(488.0, 110.0, 96.0, 28.0)),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::SharedInset, 4)]);
    }

    #[test]
    fn shared_inset_flags_under_inset_left_padded_sibling() {
        let container = div(Some(0), rect(0.0, 0.0, 600.0, 200.0));
        let mut row0 = div(Some(1), rect(0.0, 0.0, 600.0, 30.0));
        row0.padding = Edges {
            top: 4.0,
            right: 14.0,
            bottom: 4.0,
            left: 14.0,
        };
        let mut row_under = div(Some(1), rect(0.0, 30.0, 600.0, 30.0));
        row_under.padding = Edges {
            top: 4.0,
            right: 0.0,
            bottom: 4.0,
            left: space::S1U,
        };
        let mut row2 = div(Some(1), rect(0.0, 60.0, 600.0, 30.0));
        row2.padding = Edges {
            top: 4.0,
            right: 14.0,
            bottom: 4.0,
            left: 14.0,
        };
        let nodes = [
            div(None, FRAME),
            container,
            row0,
            text(2, rect(14.0, 4.0, 100.0, 20.0), "첫 행", false),
            row_under,
            text(4, rect(4.0, 34.0, 100.0, 20.0), "짧은 들여쓰기", false),
            row2,
            text(6, rect(14.0, 64.0, 100.0, 20.0), "셋째 행", false),
        ];
        assert_eq!(found(&nodes, None), vec![(Rule::SharedInset, 4)]);
    }

    #[test]
    fn shared_inset_handles_indented_majority_absolute_layers_and_filled_cards() {
        let container = div(Some(0), rect(0.0, 0.0, 600.0, 300.0));
        let lead = div(Some(1), rect(16.0, 16.0, 568.0, 20.0));
        let mut chip1 = div(Some(1), rect(16.0, 40.0, 568.0, 30.0));
        chip1.padding = Edges {
            left: space::S3U,
            ..Edges::default()
        };
        let mut chip2 = div(Some(1), rect(16.0, 74.0, 568.0, 30.0));
        chip2.padding = Edges {
            left: space::S3U,
            ..Edges::default()
        };
        let mut lead_txt = text(2, rect(16.0, 16.0, 120.0, 20.0), "제목", false);
        lead_txt.colors = Some((0xf1f2_f5ff, 0x0e11_17ff));
        let mut card = div(Some(1), rect(16.0, 110.0, 568.0, 42.0));
        card.padding = Edges {
            top: 12.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        };
        let mut card_txt = text(8, rect(28.0, 122.0, 200.0, 18.0), "카드 본문", false);
        card_txt.colors = Some((0x8d91_9aff, 0x1519_20ff));
        let avatar_row = div(Some(1), rect(16.0, 160.0, 568.0, 48.0));
        let avatar_box = div(Some(10), rect(16.0, 160.0, 48.0, 48.0));
        let mut abs_layer = div(Some(11), rect(16.0, 160.0, 32.0, 32.0));
        abs_layer.flow = Flow::Absolute;
        let nodes = [
            div(None, FRAME),
            container,
            lead,
            lead_txt,
            chip1,
            text(4, rect(28.0, 44.0, 100.0, 20.0), "근거 1", false),
            chip2,
            text(6, rect(28.0, 78.0, 100.0, 20.0), "근거 2", false),
            card,
            card_txt,
            avatar_row,
            avatar_box,
            abs_layer,
            text(10, rect(72.0, 174.0, 120.0, 20.0), "그룹 아바타", false),
        ];
        assert!(found(&nodes, None).is_empty());
    }

    #[test]
    fn shared_inset_flags_transparent_padded_wrappers_with_badges_or_nested_filled_cards() {
        const CONTAINER_BG: u32 = 0x0e11_17ff;
        const CARD_BG: u32 = 0x1519_20ff;

        let mut container = div(Some(0), rect(0.0, 0.0, 600.0, 300.0));
        container.padding = Edges {
            top: 16.0,
            right: 16.0,
            bottom: 16.0,
            left: 16.0,
        };
        let row0 = div(Some(1), rect(16.0, 16.0, 568.0, 24.0));
        let mut row0_txt = text(2, rect(16.0, 16.0, 120.0, 20.0), "제목", false);
        row0_txt.colors = Some((0xf1f2_f5ff, CONTAINER_BG));
        let row1 = div(Some(1), rect(16.0, 44.0, 568.0, 24.0));
        let mut row1_txt = text(4, rect(16.0, 44.0, 120.0, 20.0), "부제목", false);
        row1_txt.colors = Some((0xf1f2_f5ff, CONTAINER_BG));

        let mut bad_with_badge = div(Some(1), rect(16.0, 72.0, 568.0, 32.0));
        bad_with_badge.padding = Edges {
            left: space::S1U,
            right: space::S1U,
            ..Edges::default()
        };
        let mut label_txt = text(6, rect(20.0, 76.0, 80.0, 20.0), "라벨", false);
        label_txt.colors = Some((0xf1f2_f5ff, CONTAINER_BG));
        let mut badge = div(Some(6), rect(108.0, 74.0, 60.0, 24.0));
        badge.padding = Edges {
            left: space::S2U,
            right: space::S2U,
            ..Edges::default()
        };
        let mut badge_txt = text(8, rect(116.0, 76.0, 44.0, 20.0), "배지", false);
        badge_txt.colors = Some((0xf1f2_f5ff, CARD_BG));

        let mut bad_prefix_then_bg = div(Some(1), rect(16.0, 112.0, 568.0, 32.0));
        bad_prefix_then_bg.padding = Edges {
            left: space::S1U,
            right: space::S1U,
            ..Edges::default()
        };
        let mut prefix_txt = text(10, rect(20.0, 116.0, 40.0, 20.0), "태그", false);
        prefix_txt.colors = Some((0xf1f2_f5ff, CARD_BG));
        let mut body_txt = text(10, rect(68.0, 116.0, 80.0, 20.0), "본문", false);
        body_txt.colors = Some((0xf1f2_f5ff, CONTAINER_BG));

        let mut bad_outer_wrap = div(Some(1), rect(16.0, 152.0, 568.0, 56.0));
        bad_outer_wrap.padding = Edges {
            left: space::S1U,
            right: space::S1U,
            ..Edges::default()
        };
        let mut nested_card = div(Some(13), rect(20.0, 156.0, 560.0, 48.0));
        nested_card.padding = Edges {
            top: 12.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        };
        let mut nested_txt = text(14, rect(32.0, 168.0, 160.0, 20.0), "중첩 카드", false);
        nested_txt.colors = Some((0x8d91_9aff, CARD_BG));

        let mut genuine_card = div(Some(1), rect(16.0, 216.0, 568.0, 48.0));
        genuine_card.padding = Edges {
            top: 12.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        };
        let mut genuine_txt = text(16, rect(28.0, 228.0, 160.0, 20.0), "직접 카드", false);
        genuine_txt.colors = Some((0x8d91_9aff, CARD_BG));

        let nodes = [
            div(None, FRAME),
            container,
            row0,
            row0_txt,
            row1,
            row1_txt,
            bad_with_badge,
            label_txt,
            badge,
            badge_txt,
            bad_prefix_then_bg,
            prefix_txt,
            body_txt,
            bad_outer_wrap,
            nested_card,
            nested_txt,
            genuine_card,
            genuine_txt,
        ];
        assert_eq!(
            found(&nodes, None),
            vec![
                (Rule::SharedInset, 6),
                (Rule::SharedInset, 10),
                (Rule::SharedInset, 13),
            ]
        );
    }

    #[test]
    fn shared_inset_checks_bordered_text_header_and_exempts_empty_decorative_divider() {
        let container = div(Some(0), rect(0.0, 0.0, 600.0, 240.0));
        let mut header = div(Some(1), rect(0.0, 0.0, 600.0, 44.0));
        header.border = Edges {
            bottom: 1.0,
            ..Edges::default()
        };
        header.padding = Edges {
            left: 20.0,
            right: 20.0,
            top: 12.0,
            bottom: 12.0,
        };
        let header_title = text(2, rect(20.0, 12.0, 80.0, 20.0), "봇 고르기", false);
        let header_btn = interactive_div(Some(2), rect(500.0, 10.0, 80.0, 24.0));

        let mut sep = div(Some(1), rect(0.0, 44.0, 600.0, 1.0));
        sep.border = Edges {
            bottom: 1.0,
            ..Edges::default()
        };
        let mut boxed_sep = div(Some(1), rect(0.0, 45.0, 600.0, 2.0));
        boxed_sep.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };

        let mut row1 = div(Some(1), rect(0.0, 47.0, 600.0, 32.0));
        row1.padding = Edges {
            left: 12.0,
            right: 12.0,
            top: 6.0,
            bottom: 6.0,
        };
        let row1_txt = text(7, rect(12.0, 53.0, 100.0, 20.0), "검색창", false);
        let mut row2 = div(Some(1), rect(0.0, 79.0, 600.0, 32.0));
        row2.padding = Edges {
            left: 12.0,
            right: 12.0,
            top: 6.0,
            bottom: 6.0,
        };
        let row2_txt = text(9, rect(12.0, 85.0, 100.0, 20.0), "카테고리", false);

        let mismatch_nodes = [
            div(None, FRAME),
            container,
            header,
            header_title,
            header_btn,
            sep,
            boxed_sep,
            row1,
            row1_txt,
            row2,
            row2_txt,
        ];
        let mut children = vec![Vec::new(); mismatch_nodes.len()];
        for (idx, node) in mismatch_nodes.iter().enumerate() {
            if let Some(parent) = node.parent_index() {
                children[parent].push(idx);
            }
        }
        assert!(!is_decorative_divider(&mismatch_nodes, &children, 2));
        assert!(is_decorative_divider(&mismatch_nodes, &children, 5));
        assert!(is_decorative_divider(&mismatch_nodes, &children, 6));
        assert_eq!(found(&mismatch_nodes, None), vec![(Rule::SharedInset, 2)]);

        let mut aligned = mismatch_nodes.clone();
        aligned[2].padding.left = 12.0;
        aligned[2].padding.right = 12.0;
        aligned[3].bounds.x = 12.0;
        assert!(found(&aligned, None).is_empty());
    }

    #[test]
    fn decorative_divider_rejects_widget_descendants_and_non_thin_geometry() {
        let mut thin_with_text = div(Some(0), rect(0.0, 0.0, 600.0, 2.0));
        thin_with_text.border = Edges {
            bottom: 1.0,
            ..Edges::default()
        };
        let thin_text = text(1, rect(8.0, 0.0, 40.0, 2.0), "숨김", false);

        let mut thin_with_interactive = div(Some(0), rect(0.0, 4.0, 600.0, 2.0));
        thin_with_interactive.border = Edges {
            bottom: 1.0,
            ..Edges::default()
        };
        let thin_btn = interactive_div(Some(3), rect(8.0, 4.0, 40.0, 2.0));

        let mut thin_with_other = div(Some(0), rect(0.0, 8.0, 600.0, 2.0));
        thin_with_other.border = Edges {
            bottom: 1.0,
            ..Edges::default()
        };
        let thin_widget = custom_other(5, rect(8.0, 8.0, 40.0, 2.0));

        let mut tall_empty = div(Some(0), rect(0.0, 12.0, 600.0, 16.0));
        tall_empty.border = Edges {
            bottom: 1.0,
            ..Edges::default()
        };

        let dot = div(Some(0), rect(0.0, 30.0, 2.0, 2.0));

        let nodes = [
            div(None, FRAME),
            thin_with_text,
            thin_text,
            thin_with_interactive,
            thin_btn,
            thin_with_other,
            thin_widget,
            tall_empty,
            dot,
        ];
        let mut children = vec![Vec::new(); nodes.len()];
        for (idx, node) in nodes.iter().enumerate() {
            if let Some(parent) = node.parent_index() {
                children[parent].push(idx);
            }
        }
        assert!(!is_decorative_divider(&nodes, &children, 1));
        assert!(!is_decorative_divider(&nodes, &children, 3));
        assert!(!is_decorative_divider(&nodes, &children, 5));
        assert!(!is_decorative_divider(&nodes, &children, 7));
        assert!(!is_decorative_divider(&nodes, &children, 8));
    }

    #[test]
    fn shared_inset_descends_full_width_interactive_rows_and_skips_split_panes_and_full_bleed_viewports()
     {
        const BG: u32 = 0x0e11_17ff;

        let mut menu = div(Some(0), rect(0.0, 0.0, 248.0, 200.0));
        menu.padding = Edges {
            top: 5.0,
            right: 5.0,
            bottom: 5.0,
            left: 5.0,
        };
        let mut menu_hd = div(Some(1), rect(5.0, 5.0, 238.0, 30.0));
        menu_hd.padding = Edges {
            top: 7.0,
            right: 9.0,
            bottom: 7.0,
            left: 9.0,
        };
        menu_hd.border.bottom = 1.0;
        let mut menu_hd_txt = text(2, rect(14.0, 12.0, 120.0, 16.0), "제목", false);
        menu_hd_txt.colors = Some((0xf1f2_f5ff, BG));
        let mut menu_item = interactive_div(Some(1), rect(5.0, 35.0, 238.0, 32.0));
        menu_item.padding = Edges {
            top: 7.0,
            right: 9.0,
            bottom: 7.0,
            left: 9.0,
        };
        let mut menu_item_txt = text(4, rect(14.0, 42.0, 120.0, 16.0), "복사", false);
        menu_item_txt.colors = Some((0xf1f2_f5ff, BG));

        let menu_nodes = [
            div(None, FRAME),
            menu,
            menu_hd,
            menu_hd_txt,
            menu_item,
            menu_item_txt,
        ];
        assert!(found(&menu_nodes, None).is_empty());

        let modal = div(Some(0), rect(0.0, 0.0, 600.0, 400.0));
        let mut modal_hd = div(Some(1), rect(0.0, 0.0, 600.0, 44.0));
        modal_hd.padding = Edges {
            left: 20.0,
            right: 20.0,
            top: 12.0,
            bottom: 12.0,
        };
        modal_hd.border.bottom = 1.0;
        let modal_hd_txt = text(2, rect(20.0, 12.0, 80.0, 20.0), "모달", false);
        let split_body = div(Some(1), rect(0.0, 44.0, 600.0, 356.0));
        let mut left_col = div(Some(4), rect(0.0, 44.0, 200.0, 356.0));
        left_col.border.right = 1.0;
        let mut left_row0 = div(Some(5), rect(0.0, 44.0, 199.0, 36.0));
        left_row0.padding.left = 12.0;
        let left_txt0 = text(6, rect(12.0, 52.0, 80.0, 20.0), "검색", false);
        let mut left_row1 = div(Some(5), rect(0.0, 80.0, 199.0, 36.0));
        left_row1.padding.left = 12.0;
        let left_txt1 = text(8, rect(12.0, 88.0, 80.0, 20.0), "항목", false);
        let mut right_col = div(Some(4), rect(200.0, 44.0, 400.0, 356.0));
        right_col.scroll = Some(ScrollInfo { x: false, y: true });
        let right_txt = text(10, rect(220.0, 64.0, 100.0, 20.0), "상세", false);

        let split_nodes = [
            div(None, FRAME),
            modal,
            modal_hd,
            modal_hd_txt,
            split_body,
            left_col,
            left_row0,
            left_txt0,
            left_row1,
            left_txt1,
            right_col,
            right_txt,
        ];
        assert!(found(&split_nodes, None).is_empty());

        let editor_box = div(Some(0), rect(0.0, 0.0, 600.0, 300.0));
        let mut ed_hd = div(Some(1), rect(0.0, 0.0, 600.0, 36.0));
        ed_hd.padding.left = 10.0;
        ed_hd.border.bottom = 1.0;
        let ed_hd_txt = text(2, rect(10.0, 8.0, 80.0, 20.0), "YAML", false);
        let ed_wrap = interactive_div(Some(1), rect(0.0, 36.0, 600.0, 240.0));
        let ed_hook = custom_other(4, rect(0.0, 36.0, 600.0, 240.0));

        let editor_nodes = [
            div(None, FRAME),
            editor_box,
            ed_hd,
            ed_hd_txt,
            ed_wrap,
            ed_hook,
        ];
        assert!(found(&editor_nodes, None).is_empty());
    }

    #[test]
    fn shared_inset_does_not_exempt_gapped_card_grids_non_scrollable_cards_or_unbounded_headers() {
        let unpadded = div(Some(0), rect(0.0, 0.0, 600.0, 400.0));
        let mut lead = div(Some(1), rect(0.0, 0.0, 600.0, 32.0));
        lead.padding.left = 16.0;
        lead.padding.right = 16.0;
        let lead_txt = text(2, rect(16.0, 6.0, 100.0, 20.0), "제목", false);
        let mut lead2 = div(Some(1), rect(0.0, 32.0, 600.0, 32.0));
        lead2.padding.left = 16.0;
        lead2.padding.right = 16.0;
        let lead2_txt = text(4, rect(16.0, 38.0, 100.0, 20.0), "부제", false);

        let card_grid_row = div(Some(1), rect(0.0, 72.0, 600.0, 160.0));
        let mut card_left = div(Some(6), rect(0.0, 72.0, 294.0, 160.0));
        card_left.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        let card_left_a = text(7, rect(12.0, 84.0, 120.0, 20.0), "카드 A", false);
        let card_left_b = text(7, rect(12.0, 110.0, 120.0, 20.0), "값 A", false);
        let mut card_right = div(Some(6), rect(306.0, 72.0, 294.0, 160.0));
        card_right.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        let card_right_a = text(10, rect(318.0, 84.0, 120.0, 20.0), "카드 B", false);
        let card_right_b = text(10, rect(318.0, 110.0, 120.0, 20.0), "값 B", false);

        let grid_nodes = [
            div(None, FRAME),
            unpadded.clone(),
            lead.clone(),
            lead_txt.clone(),
            lead2.clone(),
            lead2_txt.clone(),
            card_grid_row,
            card_left,
            card_left_a,
            card_left_b,
            card_right,
            card_right_a,
            card_right_b,
        ];
        assert_eq!(found(&grid_nodes, None), vec![(Rule::SharedInset, 6)]);

        let mut static_bordered = div(Some(1), rect(0.0, 72.0, 600.0, 160.0));
        static_bordered.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        let static_hd = div(Some(6), rect(1.0, 73.0, 598.0, 36.0));
        let static_body = div(Some(6), rect(1.0, 109.0, 598.0, 122.0));
        let static_card_nodes = [
            div(None, FRAME),
            unpadded.clone(),
            lead.clone(),
            lead_txt.clone(),
            lead2.clone(),
            lead2_txt.clone(),
            static_bordered,
            static_hd,
            static_body,
        ];
        assert_eq!(
            found(&static_card_nodes, None),
            vec![(Rule::SharedInset, 6)]
        );

        let mut drawer_bordered = div(Some(1), rect(0.0, 72.0, 600.0, 160.0));
        drawer_bordered.border = Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        let mut drawer_hd = div(Some(6), rect(1.0, 73.0, 598.0, 36.0));
        drawer_hd.padding.left = 12.0;
        let drawer_hd_txt = text(7, rect(13.0, 81.0, 80.0, 20.0), "진단", false);
        let mut drawer_scroll =
            scrolling(div(Some(6), rect(1.0, 109.0, 598.0, 122.0)), false, true);
        drawer_scroll.padding.left = 12.0;
        let drawer_body_txt = text(9, rect(13.0, 117.0, 80.0, 20.0), "내용", false);
        let drawer_nodes = [
            div(None, FRAME),
            unpadded,
            lead,
            lead_txt,
            lead2,
            lead2_txt,
            drawer_bordered,
            drawer_hd,
            drawer_hd_txt,
            drawer_scroll,
            drawer_body_txt,
        ];
        assert!(found(&drawer_nodes, None).is_empty());

        let mut valid_tl = div(Some(0), rect(0.0, 0.0, 260.0, 52.0));
        valid_tl.padding = Edges {
            left: 80.0,
            right: 14.0,
            ..Edges::default()
        };
        let mut tall_tl = valid_tl.clone();
        tall_tl.bounds.h = 96.0;
        let mut symmetric_tl = valid_tl.clone();
        symmetric_tl.padding.right = 80.0;
        assert_eq!(
            is_traffic_light_header(&valid_tl, &FRAME),
            crate::theme::TRAFFIC_LIGHT_INSET_PX > 0.0
        );
        assert!(!is_traffic_light_header(&tall_tl, &FRAME));
        assert!(!is_traffic_light_header(&symmetric_tl, &FRAME));
    }
}
