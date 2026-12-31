use std::ops::DerefMut;
use std::sync::Arc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, LineLayout, Pixels, ShapedLine, SharedString, TextAlign, TextStyle,
    WhiteSpace, Window, point, px, size,
};

use crate::theme::{border, type_scale};

const TRACKING: f32 = type_scale::BODY * -0.012;

pub struct PageText(SharedString);

impl PageText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self(text.into())
    }
}

fn shape(text: &str, style: &TextStyle, window: &Window) -> ShapedLine {
    let mut line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        style.font_size.to_pixels(window.rem_size()),
        &[style.to_run(text.len())],
        None,
    );
    let mut runs = line.runs.clone();
    let mut shift = px(0.0);
    for glyph in runs.iter_mut().flat_map(|run| run.glyphs.iter_mut()) {
        glyph.position.x += shift;
        shift += px(TRACKING);
    }
    let tracked = LineLayout {
        font_size: line.font_size,
        width: line.width + shift,
        ascent: line.ascent,
        descent: line.descent,
        runs,
        len: line.len,
    };
    *line.deref_mut() = Arc::new(tracked);
    line
}

fn wrap<'a>(text: &'a str, limit: Pixels, x_at: impl Fn(usize) -> Pixels) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let (mut start, mut after_space) = (0, None);
    for (index, letter) in text.char_indices() {
        let end = index + letter.len_utf8();
        if letter == ' ' {
            after_space = Some(end);
        } else if index > start && x_at(end) - x_at(start) > limit {
            let next = after_space.take().unwrap_or(index);
            lines.push(text[start..next].trim_end());
            start = next;
        }
    }
    lines.push(&text[start..]);
    lines
}

fn lines(text: &str, style: &TextStyle, width: Option<Pixels>, window: &Window) -> Vec<ShapedLine> {
    let width = width.filter(|_| style.white_space == WhiteSpace::Normal);
    text.split('\n')
        .flat_map(|paragraph| {
            let whole = shape(paragraph, style, window);
            match width {
                Some(width) if whole.width > width + px(border::HAIRLINE) => {
                    wrap(paragraph, width, |index| whole.x_for_index(index))
                        .into_iter()
                        .map(|line| shape(line, style, window))
                        .collect()
                }
                _ => vec![whole],
            }
        })
        .collect()
}

fn line_height(style: &TextStyle, window: &Window) -> Pixels {
    let font_size = style.font_size.to_pixels(window.rem_size());
    style
        .line_height
        .to_pixels(font_size.into(), window.rem_size())
}

#[cfg(feature = "gallery-observe")]
fn observe(text: &str, shaped: &[ShapedLine], style: &TextStyle, window: &Window) {
    window.observe_shaped_text(text, shaped, line_height(style, window));
}

#[cfg(not(feature = "gallery-observe"))]
fn observe(_: &str, _: &[ShapedLine], _: &TextStyle, _: &Window) {}

impl IntoElement for PageText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PageText {
    type RequestLayoutState = TextStyle;
    type PrepaintState = Vec<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, TextStyle) {
        let style = window.text_style();
        let text = self.0.clone();
        let measured = style.clone();
        let layout = window.request_measured_layout(
            Default::default(),
            move |known, available, window, _| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let lines = lines(&text, &measured, width, window);
                let widest = lines
                    .iter()
                    .fold(px(0.0), |widest, line| widest.max(line.width));
                size(widest, line_height(&measured, window) * lines.len() as f32)
            },
        );
        (layout, style)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        style: &mut TextStyle,
        window: &mut Window,
        _: &mut App,
    ) -> Vec<ShapedLine> {
        let shaped = lines(&self.0, style, Some(bounds.size.width), window);
        observe(&self.0, &shaped, style, window);
        shaped
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        style: &mut TextStyle,
        lines: &mut Vec<ShapedLine>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = line_height(style, window);
        for (row, line) in lines.iter().enumerate() {
            let slack = bounds.size.width - line.width;
            let indent = match style.text_align {
                TextAlign::Left => px(0.0),
                TextAlign::Center => slack / 2.0,
                TextAlign::Right => slack,
            };
            let origin = bounds.origin + point(indent, height * row as f32);
            line.paint(origin, height, window, cx).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_breaks_at_spaces_and_splits_only_words_wider_than_the_line() {
        let wrapped = |text: &'static str| wrap(text, px(5.0), |index| px(index as f32));
        assert_eq!(wrapped("abcde"), ["abcde"]);
        assert_eq!(wrapped("abc de fg"), ["abc", "de fg"]);
        assert_eq!(wrapped("ab /cdefghij"), ["ab", "/cdef", "ghij"]);
    }
}
