use serde_json::{Value, json};

use super::tree::{LayoutNode, NodeKind, Rect, ancestors, nearest_id, nearest_source};
use crate::theme::space;

pub const TOLERANCE: f32 = 0.5;
pub const CRUSH_MAX_WIDTH: f32 = 28.0;
pub const CRUSH_MIN_HEIGHT: f32 = 44.0;
pub const CRUSH_MIN_CHARS: usize = 2;
pub const MODAL_INSET: f32 = space::S6U;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    WindowOverflow,
    TextCrush,
    TextClipped,
}

pub const RULES: &[Rule] = &[Rule::WindowOverflow, Rule::TextCrush, Rule::TextClipped];

impl Rule {
    pub fn code(self) -> &'static str {
        match self {
            Rule::WindowOverflow => "L01",
            Rule::TextCrush => "L02",
            Rule::TextClipped => "L03",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Rule::WindowOverflow => "window-overflow",
            Rule::TextCrush => "text-crush",
            Rule::TextClipped => "text-clipped",
        }
    }

    fn evaluate(self, scene: &Scene) -> Vec<Violation> {
        match self {
            Rule::WindowOverflow => window_overflow(scene),
            Rule::TextCrush => text_crush(scene),
            Rule::TextClipped => text_clipped(scene),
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

#[cfg(test)]
mod tests {
    use super::{
        CRUSH_MAX_WIDTH, CRUSH_MIN_HEIGHT, MODAL_INSET, RULES, Rule, Scene, TOLERANCE, evaluate,
    };
    use crate::gallery::tree::{Edges, Flow, LayoutNode, NodeKind, Rect, ScrollInfo, TextInfo};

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
        assert_eq!(codes, ["L01", "L02", "L03"]);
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
}
