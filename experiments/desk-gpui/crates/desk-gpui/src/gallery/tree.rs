use gpui::Window;
use serde_json::{Value, json};

pub const AVAILABLE: bool = cfg!(feature = "gallery-observe");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Rect {
            x,
            y,
            w: (self.right().min(other.right()) - x).max(0.0),
            h: (self.bottom().min(other.bottom()) - y).max(0.0),
        }
    }

    pub fn inset(&self, by: f32) -> Rect {
        Rect {
            x: self.x + by,
            y: self.y + by,
            w: (self.w - 2.0 * by).max(0.0),
            h: (self.h - 2.0 * by).max(0.0),
        }
    }

    fn json(&self) -> Value {
        json!([self.x, self.y, self.w, self.h])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    fn json(&self) -> Value {
        json!([self.top, self.right, self.bottom, self.left])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Div,
    Text,
    Image,
    Svg,
    Canvas,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    InFlow,
    Absolute,
    Overlay,
}

impl NodeKind {
    const NAMES: [(NodeKind, &'static str); 6] = [
        (NodeKind::Div, "Div"),
        (NodeKind::Text, "Text"),
        (NodeKind::Image, "Image"),
        (NodeKind::Svg, "Svg"),
        (NodeKind::Canvas, "Canvas"),
        (NodeKind::Other, "Other"),
    ];

    pub fn name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or("", |(_, name)| name)
    }
}

impl Flow {
    const NAMES: [(Flow, &'static str); 3] = [
        (Flow::InFlow, "InFlow"),
        (Flow::Absolute, "Absolute"),
        (Flow::Overlay, "Overlay"),
    ];

    pub fn name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find(|(flow, _)| *flow == self)
            .map_or("", |(_, name)| name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollInfo {
    pub x: bool,
    pub y: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextInfo {
    pub text: String,
    pub chars: usize,
    pub lines: usize,
    pub size: f32,
    pub line_height: f32,
    pub truncated: bool,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    pub parent: Option<u32>,
    pub kind: NodeKind,
    pub id: Option<String>,
    pub source: Option<String>,
    pub bounds: Rect,
    pub clip: Rect,
    pub mask: Option<Rect>,
    pub border: Edges,
    pub padding: Edges,
    pub gap: Option<(f32, f32)>,
    pub flow: Flow,
    pub scroll: Option<ScrollInfo>,
    pub interactive: bool,
    pub text: Option<TextInfo>,
    pub colors: Option<(u32, u32)>,
}

impl LayoutNode {
    pub fn parent_index(&self) -> Option<usize> {
        self.parent.map(|parent| parent as usize)
    }

    pub fn scrolls_x(&self) -> bool {
        self.scroll.is_some_and(|scroll| scroll.x)
    }

    pub fn scrolls_y(&self) -> bool {
        self.scroll.is_some_and(|scroll| scroll.y)
    }

    pub fn json(&self) -> Value {
        json!({
            "parent": self.parent,
            "kind": self.kind.name(),
            "id": self.id,
            "source": self.source,
            "bounds": self.bounds.json(),
            "clip": self.clip.json(),
            "mask": self.mask.as_ref().map(Rect::json),
            "border": self.border.json(),
            "padding": self.padding.json(),
            "gap": self.gap.map(|(x, y)| json!([x, y])),
            "flow": self.flow.name(),
            "scroll": self.scroll.map(|scroll| json!([scroll.x, scroll.y])),
            "interactive": self.interactive,
            "text": self.text.as_ref().map(|text| json!({
                "text": text.text,
                "chars": text.chars,
                "lines": text.lines,
                "size": text.size,
                "line_height": text.line_height,
                "truncated": text.truncated,
                "shaped": [text.width, text.height],
            })),
            "colors": self.colors.map(|(fg, bg)| json!([format!("{fg:08x}"), format!("{bg:08x}")])),
        })
    }
}

pub fn first_child(nodes: &[LayoutNode], parent: usize) -> Option<usize> {
    nodes
        .iter()
        .position(|node| node.parent_index() == Some(parent))
}

pub fn ancestors(nodes: &[LayoutNode], index: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(nodes[index].parent_index(), |at| nodes[*at].parent_index())
}

pub fn nearest_source(nodes: &[LayoutNode], index: usize) -> Option<&str> {
    std::iter::once(index)
        .chain(ancestors(nodes, index))
        .find_map(|at| nodes[at].source.as_deref())
}

pub fn nearest_id(nodes: &[LayoutNode], index: usize) -> Option<&str> {
    std::iter::once(index)
        .chain(ancestors(nodes, index))
        .find_map(|at| nodes[at].id.as_deref())
}

#[cfg(feature = "gallery-observe")]
pub fn begin(window: &mut Window) {
    window.observe_begin();
}

#[cfg(not(feature = "gallery-observe"))]
pub fn begin(_window: &mut Window) {}

#[cfg(feature = "gallery-observe")]
pub fn deferred_count(window: &Window) -> usize {
    window.observe_deferred_count()
}

#[cfg(not(feature = "gallery-observe"))]
pub fn deferred_count(_window: &Window) -> usize {
    0
}

#[cfg(feature = "gallery-observe")]
pub fn prepaint_deferred_from(window: &mut Window, start: usize, cx: &mut gpui::App) {
    window.observe_prepaint_deferred_from(start, cx);
}

#[cfg(not(feature = "gallery-observe"))]
pub fn prepaint_deferred_from(_window: &mut Window, _start: usize, _cx: &mut gpui::App) {}

#[cfg(feature = "gallery-observe")]
pub fn take(window: &mut Window) -> Vec<LayoutNode> {
    observed::convert(window.observe_take())
}

#[cfg(not(feature = "gallery-observe"))]
pub fn take(_window: &mut Window) -> Vec<LayoutNode> {
    Vec::new()
}

#[cfg(feature = "gallery-observe")]
mod observed {
    use gpui::observe::ObservedNode;
    use gpui::{Bounds, Pixels};

    use super::{Edges, Flow, LayoutNode, NodeKind, Rect, ScrollInfo, TextInfo};

    const SOURCE_ANCHORS: [&str; 2] = ["crates/desk-gpui/", "crates/desk-protocol/"];
    const GPUI_ANCHOR: &str = "gpui-observe/";

    fn rect(bounds: &Bounds<Pixels>) -> Rect {
        Rect {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            w: bounds.size.width.into(),
            h: bounds.size.height.into(),
        }
    }

    fn edges(values: [f32; 4]) -> Edges {
        Edges {
            top: values[0],
            right: values[1],
            bottom: values[2],
            left: values[3],
        }
    }

    fn portable(path: &str) -> String {
        for anchor in SOURCE_ANCHORS {
            if let Some(at) = path.find(anchor) {
                return path[at..].to_string();
            }
        }
        match path.find(GPUI_ANCHOR) {
            Some(at) => format!("gpui/{}", &path[at + GPUI_ANCHOR.len()..]),
            None => path.to_string(),
        }
    }

    fn kind(node: &ObservedNode) -> NodeKind {
        let name = node.kind;
        if node.text.is_some() {
            NodeKind::Text
        } else if name.starts_with("gpui::elements::div::") {
            NodeKind::Div
        } else if name.starts_with("gpui::elements::img::") {
            NodeKind::Image
        } else if name.starts_with("gpui::elements::svg::") {
            NodeKind::Svg
        } else if name.starts_with("gpui::elements::canvas::") {
            NodeKind::Canvas
        } else {
            NodeKind::Other
        }
    }

    fn flow(node: &ObservedNode) -> Flow {
        let name = node.kind;
        if name.starts_with("gpui::elements::deferred::")
            || name.starts_with("gpui::elements::anchored::")
        {
            Flow::Overlay
        } else if node
            .style
            .as_ref()
            .is_some_and(|style| style.position == "Absolute")
        {
            Flow::Absolute
        } else {
            Flow::InFlow
        }
    }

    fn scroll(node: &ObservedNode) -> Option<ScrollInfo> {
        let info = match node.style.as_ref() {
            Some(style) => ScrollInfo {
                x: style.overflow.0 == "Scroll",
                y: style.overflow.1 == "Scroll",
            },
            None => ScrollInfo {
                x: false,
                y: node.kind.starts_with("gpui::elements::list::"),
            },
        };
        (info.x || info.y).then_some(info)
    }

    fn text(node: &ObservedNode) -> Option<TextInfo> {
        node.text.as_ref().map(|text| TextInfo {
            text: text.text.clone(),
            chars: text.text.chars().filter(|c| !c.is_whitespace()).count(),
            lines: text.lines,
            size: text.font_size,
            line_height: text.line_height,
            truncated: text.shown != text.text,
            width: text.width,
            height: text.height,
        })
    }

    fn nearest_background(nodes: &[ObservedNode], index: usize) -> Option<u32> {
        std::iter::successors(Some(index), |at| nodes[*at].parent)
            .find_map(|at| nodes[at].style.as_ref()?.background_color)
    }

    pub fn convert(nodes: Vec<ObservedNode>) -> Vec<LayoutNode> {
        nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let style = node.style.as_ref();
                LayoutNode {
                    parent: node.parent.map(|parent| parent as u32),
                    kind: kind(node),
                    id: node.id.clone(),
                    source: node.source.as_deref().map(portable),
                    bounds: rect(&node.bounds),
                    clip: rect(&node.clip),
                    mask: node.mask.as_ref().map(rect),
                    border: style.map_or_else(Edges::default, |style| edges(style.border)),
                    padding: style.map_or_else(Edges::default, |style| edges(style.padding)),
                    gap: style.map(|style| style.gap),
                    flow: flow(node),
                    scroll: scroll(node),
                    interactive: style.is_some_and(|style| style.interactive),
                    text: text(node),
                    colors: node
                        .text
                        .as_ref()
                        .and_then(|text| Some((text.color?, nearest_background(&nodes, index)?))),
                }
            })
            .collect()
    }
}
