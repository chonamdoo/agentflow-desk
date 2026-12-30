use crate::theme::{component_size, dim};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Div, Element, ElementId, FocusHandle, FontWeight,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, InteractiveElement, IntoElement,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Rgba, ScrollHandle, SharedString, Stateful, Styled, StyledText, TextLayout, Window, div,
    fill, point, prelude::*, px, rgb, rgba, size,
};

use crate::theme::{ThemeMode, ThemePalette, border, radius, space, transparent, type_scale};

pub type SharedChatTextSelection = Rc<RefCell<ChatTextSelection>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextCursorPos {
    pub block_id: u64,
    pub offset: usize,
}

struct RegisteredBlock {
    block_id: u64,
    text: String,
    bounds: Bounds<Pixels>,
    layout: Option<TextLayout>,
}

#[derive(Default)]
pub struct ChatTextSelection {
    blocks: Vec<RegisteredBlock>,
    anchor: Option<TextCursorPos>,
    head: Option<TextCursorPos>,
    is_dragging: bool,
    drag_listeners_registered: bool,
    pressed_link: Option<(u64, String)>,
}

impl ChatTextSelection {
    pub fn shared() -> SharedChatTextSelection {
        Rc::new(RefCell::new(Self::default()))
    }

    pub fn begin_frame(&mut self) {
        self.blocks.clear();
        self.drag_listeners_registered = false;
    }

    pub fn register_block(&mut self, block_id: u64, layout: TextLayout) {
        let text = layout.text();
        let bounds = layout.bounds();
        if let Some(existing) = self.blocks.iter_mut().find(|b| b.block_id == block_id) {
            existing.text = text;
            existing.bounds = bounds;
            existing.layout = Some(layout);
            return;
        }
        self.blocks.push(RegisteredBlock {
            block_id,
            text,
            bounds,
            layout: Some(layout),
        });
    }

    #[cfg(test)]
    pub fn register_test_block(&mut self, block_id: u64, text: &str, bounds: Bounds<Pixels>) {
        if let Some(existing) = self.blocks.iter_mut().find(|b| b.block_id == block_id) {
            existing.text = text.to_string();
            existing.bounds = bounds;
            existing.layout = None;
            return;
        }
        self.blocks.push(RegisteredBlock {
            block_id,
            text: text.to_string(),
            bounds,
            layout: None,
        });
    }

    pub fn clear(&mut self) {
        self.anchor = None;
        self.head = None;
        self.is_dragging = false;
    }

    pub fn start_drag(&mut self, block_id: u64, offset: usize) {
        let clamped = self.clamp_offset(block_id, offset);
        let pos = TextCursorPos {
            block_id,
            offset: clamped,
        };
        self.anchor = Some(pos);
        self.head = Some(pos);
        self.is_dragging = true;
    }

    pub fn set_pressed_link(&mut self, block_id: u64, target: Option<String>) {
        self.pressed_link = target.map(|t| (block_id, t));
    }

    pub fn resolve_link_click_on_release(
        &mut self,
        block_id: u64,
        released_target: Option<&str>,
    ) -> Option<String> {
        let matched_block = self
            .pressed_link
            .as_ref()
            .is_some_and(|(pressed_block, _)| *pressed_block == block_id);
        if !matched_block {
            return None;
        }
        let (_, expected) = self.pressed_link.take()?;
        if !self.is_collapsed() {
            return None;
        }
        let released = released_target?;
        if released == expected {
            self.finish_drag();
            Some(expected)
        } else {
            None
        }
    }

    pub fn update_drag_to_pos(&mut self, pos: TextCursorPos) -> bool {
        if !self.is_dragging {
            return false;
        }
        let clamped = TextCursorPos {
            block_id: pos.block_id,
            offset: self.clamp_offset(pos.block_id, pos.offset),
        };
        if self.head == Some(clamped) {
            return false;
        }
        self.head = Some(clamped);
        if !self.is_collapsed() {
            self.pressed_link = None;
        }
        true
    }

    pub fn finish_drag(&mut self) {
        self.is_dragging = false;
        if self.is_collapsed() {
            self.clear();
        } else {
            self.pressed_link = None;
        }
    }

    pub fn select_word_at(&mut self, block_id: u64, offset: usize) {
        self.pressed_link = None;
        let Some(block) = self.blocks.iter().find(|b| b.block_id == block_id) else {
            return;
        };
        let range = word_range_at(&block.text, offset);
        self.anchor = Some(TextCursorPos {
            block_id,
            offset: range.start,
        });
        self.head = Some(TextCursorPos {
            block_id,
            offset: range.end,
        });
        self.is_dragging = false;
    }

    pub fn select_block(&mut self, block_id: u64) {
        self.pressed_link = None;
        let Some(block) = self.blocks.iter().find(|b| b.block_id == block_id) else {
            return;
        };
        let end = block.text.len();
        self.anchor = Some(TextCursorPos {
            block_id,
            offset: 0,
        });
        self.head = Some(TextCursorPos {
            block_id,
            offset: end,
        });
        self.is_dragging = false;
    }

    pub fn is_collapsed(&self) -> bool {
        match (self.anchor, self.head) {
            (Some(a), Some(h)) => a == h,
            _ => true,
        }
    }

    pub fn has_selection(&self) -> bool {
        !self.is_collapsed() && self.normalized_span().is_some()
    }

    pub fn is_dragging(&self) -> bool {
        self.is_dragging
    }

    pub fn hit_test(&self, pos: Point<Pixels>) -> Option<TextCursorPos> {
        if self.blocks.is_empty() {
            return None;
        }

        let ordered = self.ordered_block_indices();

        for &idx in &ordered {
            let block = &self.blocks[idx];
            if block.bounds.contains(&pos) {
                let offset = block_offset_for_position(block, pos);
                return Some(TextCursorPos {
                    block_id: block.block_id,
                    offset,
                });
            }
        }

        let first = &self.blocks[ordered[0]];
        if pos.y < first.bounds.top() {
            return Some(TextCursorPos {
                block_id: first.block_id,
                offset: 0,
            });
        }

        let last = &self.blocks[*ordered.last().expect("non-empty")];
        if pos.y > last.bounds.bottom() {
            return Some(TextCursorPos {
                block_id: last.block_id,
                offset: last.text.len(),
            });
        }

        for &idx in &ordered {
            let block = &self.blocks[idx];
            if pos.y >= block.bounds.top() && pos.y <= block.bounds.bottom() {
                let clamped_x = if pos.x < block.bounds.left() {
                    block.bounds.left()
                } else if pos.x > block.bounds.right() {
                    block.bounds.right()
                } else {
                    pos.x
                };
                let offset = block_offset_for_position(block, point(clamped_x, pos.y));
                return Some(TextCursorPos {
                    block_id: block.block_id,
                    offset,
                });
            }
        }

        for pair in ordered.windows(2) {
            let upper = &self.blocks[pair[0]];
            let lower = &self.blocks[pair[1]];
            if pos.y >= upper.bounds.bottom() && pos.y <= lower.bounds.top() {
                let dist_upper = f32::from(pos.y - upper.bounds.bottom());
                let dist_lower = f32::from(lower.bounds.top() - pos.y);
                if dist_upper <= dist_lower {
                    return Some(TextCursorPos {
                        block_id: upper.block_id,
                        offset: upper.text.len(),
                    });
                }
                return Some(TextCursorPos {
                    block_id: lower.block_id,
                    offset: 0,
                });
            }
        }

        let nearest = ordered
            .iter()
            .copied()
            .min_by(|&a, &b| {
                let da = vertical_distance(self.blocks[a].bounds, pos.y);
                let db = vertical_distance(self.blocks[b].bounds, pos.y);
                da.total_cmp(&db)
            })
            .expect("non-empty");
        let block = &self.blocks[nearest];
        let offset = if pos.y < block.bounds.top() {
            0
        } else {
            block.text.len()
        };
        Some(TextCursorPos {
            block_id: block.block_id,
            offset,
        })
    }

    pub fn selection_range_for_block(&self, block_id: u64) -> Option<Range<usize>> {
        let (start_ord, start_off, end_ord, end_off) = self.normalized_span()?;
        let ordered = self.ordered_block_indices();
        let target_ord = ordered
            .iter()
            .position(|&idx| self.blocks[idx].block_id == block_id)?;
        let block = &self.blocks[ordered[target_ord]];

        if target_ord < start_ord || target_ord > end_ord {
            return None;
        }
        if start_ord == end_ord {
            let s = clamp_char_boundary(&block.text, start_off);
            let e = clamp_char_boundary(&block.text, end_off);
            return (s < e).then_some(s..e);
        }
        if target_ord == start_ord {
            let s = clamp_char_boundary(&block.text, start_off);
            let e = block.text.len();
            return (s < e).then_some(s..e);
        }
        if target_ord == end_ord {
            let e = clamp_char_boundary(&block.text, end_off);
            return (e > 0).then_some(0..e);
        }
        let e = block.text.len();
        (e > 0).then_some(0..e)
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start_ord, start_off, end_ord, end_off) = self.normalized_span()?;
        let ordered = self.ordered_block_indices();
        let mut parts: Vec<&str> = Vec::new();

        for (ord, &block_idx) in ordered.iter().enumerate() {
            if ord < start_ord || ord > end_ord {
                continue;
            }
            let text = &self.blocks[block_idx].text;
            let slice = if start_ord == end_ord {
                let s = clamp_char_boundary(text, start_off);
                let e = clamp_char_boundary(text, end_off);
                &text[s..e.max(s)]
            } else if ord == start_ord {
                let s = clamp_char_boundary(text, start_off);
                &text[s..]
            } else if ord == end_ord {
                let e = clamp_char_boundary(text, end_off);
                &text[..e]
            } else {
                text.as_str()
            };
            parts.push(slice);
        }

        let joined = parts.join("\n");
        if joined.is_empty() {
            None
        } else {
            Some(joined)
        }
    }

    fn normalized_span(&self) -> Option<(usize, usize, usize, usize)> {
        let anchor = self.anchor?;
        let head = self.head?;
        if anchor == head {
            return None;
        }
        let ordered = self.ordered_block_indices();
        let a_ord = ordered
            .iter()
            .position(|&idx| self.blocks[idx].block_id == anchor.block_id)?;
        let h_ord = ordered
            .iter()
            .position(|&idx| self.blocks[idx].block_id == head.block_id)?;

        if a_ord < h_ord || (a_ord == h_ord && anchor.offset <= head.offset) {
            Some((a_ord, anchor.offset, h_ord, head.offset))
        } else {
            Some((h_ord, head.offset, a_ord, anchor.offset))
        }
    }

    fn ordered_block_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.blocks.len()).collect();
        indices.sort_by(|&a, &b| {
            let ba = self.blocks[a].bounds;
            let bb = self.blocks[b].bounds;
            let ya = f32::from(ba.top());
            let yb = f32::from(bb.top());
            if (ya - yb).abs() > 1.0 {
                ya.total_cmp(&yb)
            } else {
                f32::from(ba.left()).total_cmp(&f32::from(bb.left()))
            }
        });
        indices
    }

    fn clamp_offset(&self, block_id: u64, offset: usize) -> usize {
        self.blocks
            .iter()
            .find(|b| b.block_id == block_id)
            .map(|b| clamp_char_boundary(&b.text, offset))
            .unwrap_or(0)
    }
}

pub fn make_block_id(card_ix: usize, section: u8, block_ix: usize) -> u64 {
    ((section as u64) << 56)
        | (((card_ix as u64) & 0x0fff_ffff) << 24)
        | ((block_ix as u64) & 0x00ff_ffff)
}

pub fn selection_highlight_color(mode: ThemeMode) -> Rgba {
    rgba(ThemePalette::for_mode(mode).text_selection_bg)
}

#[derive(Debug, Clone)]
pub struct ContextMenuTarget {
    pub position: Point<Pixels>,
    pub message_text: String,
    pub item_id: String,
}

pub fn excerpt_for_followup(text: &str, max_chars: usize) -> String {
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return String::new();
    }
    let snippet = crate::ui_components::truncate_utf8_preview(&compact, max_chars, "…");
    format!("> \"{snippet}\"\n\n")
}

pub fn matches_chat_search(query: &str, haystack: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&q.to_lowercase())
}

pub const CONTEXT_MENU_WIDTH_PX: f32 = dim::legacy::D248;

pub type ContextMenuItemRects = Rc<RefCell<Vec<(f32, f32)>>>;

pub fn context_menu_max_height(viewport_height: f32) -> f32 {
    (viewport_height - space::S4U).max(component_size::CONTROL_LG)
}

pub fn wrap_menu_index(current: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let cur = (current.min(count - 1)) as isize;
    let total = count as isize;
    ((cur + delta).rem_euclid(total)) as usize
}

pub fn context_menu_scroll_to_active(
    scroll: &ScrollHandle,
    index: usize,
    count: usize,
    rects: Option<&[(f32, f32)]>,
) {
    if count == 0 {
        return;
    }
    let max_scroll = f32::from(scroll.max_offset().height).max(0.0);
    if max_scroll <= 0.0 || index == 0 {
        scroll.set_offset(point(px(0.0), px(0.0)));
        return;
    }
    if index + 1 >= count {
        scroll.set_offset(point(px(0.0), px(-max_scroll)));
        return;
    }
    let viewport_h = f32::from(scroll.bounds().size.height).max(0.0);
    let current_top = (-f32::from(scroll.offset().y)).max(0.0);
    let (item_top, item_bottom) = rects
        .and_then(|slice| slice.get(index).copied())
        .unwrap_or_else(|| {
            let top = (index as f32) * component_size::CONTROL_SM;
            (top, top + component_size::CONTROL_SM)
        });
    let next_top = if item_top < current_top {
        item_top
    } else if viewport_h > 0.0 && item_bottom > current_top + viewport_h {
        item_bottom - viewport_h
    } else {
        current_top
    };
    scroll.set_offset(point(px(0.0), px(-next_top.clamp(0.0, max_scroll))));
}

pub fn context_menu_scroll_container(
    id: impl Into<ElementId>,
    viewport_height: f32,
    scroll_handle: &ScrollHandle,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    context_menu_container(id, palette)
        .max_h(px(context_menu_max_height(viewport_height)))
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
}

pub fn context_menu_scroll_container_with_bounds(
    id: impl Into<ElementId>,
    viewport_height: f32,
    scroll_handle: &ScrollHandle,
    item_rects: ContextMenuItemRects,
    item_child_indices: Vec<usize>,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let pad = space::S1U + border::HAIRLINE;
    context_menu_scroll_container(id, viewport_height, scroll_handle, palette)
        .on_children_prepainted(move |children, _, _| {
            let Some(first) = children.first() else {
                item_rects.borrow_mut().clear();
                return;
            };
            let first_top = f32::from(first.origin.y);
            let mut measured = Vec::with_capacity(item_child_indices.len());
            for &child_ix in &item_child_indices {
                if let Some(bounds) = children.get(child_ix) {
                    let top = (f32::from(bounds.origin.y) - first_top).max(0.0);
                    let bottom = top + f32::from(bounds.size.height) + pad;
                    measured.push((top, bottom));
                }
            }
            *item_rects.borrow_mut() = measured;
        })
}

pub fn context_menu_container(
    id: impl Into<ElementId>,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .w(px(CONTEXT_MENU_WIDTH_PX))
        .p(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
}

pub fn context_menu_divider(palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .h(px(border::HAIRLINE))
        .my(px(space::S1U))
        .px(px(space::S2U))
        .child(
            div()
                .w_full()
                .h(px(border::HAIRLINE))
                .bg(rgba(palette.line)),
        )
}

pub fn context_menu_section_label(label: &'static str, palette: &'static ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .text_size(px(type_scale::XS3))
        .line_height(px(type_scale::LH_XS3))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(palette.fg4))
        .child(label)
}

fn context_menu_item_base(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    active: bool,
    danger: bool,
    palette: &'static ThemePalette,
    on_click: Rc<dyn Fn(&mut Window, &mut App)>,
) -> Stateful<Div> {
    let mut row = div()
        .id(id)
        .w_full()
        .flex_shrink_0()
        .min_h(px(component_size::CONTROL_SM))
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .when(danger, |el| {
            el.text_color(rgb(palette.failed))
                .when(active, |s| s.bg(palette.tint_bg(palette.failed)))
                .hover(|s| s.bg(palette.tint_bg(palette.failed)))
        })
        .when(!danger, |el| {
            el.text_color(if active {
                rgb(palette.fg)
            } else {
                rgb(palette.fg2)
            })
            .when(active, |s| s.bg(rgb(palette.s2)))
            .hover(|s| s.bg(rgb(palette.s2)).text_color(rgb(palette.fg)))
            .active(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::NORMAL)
                .truncate()
                .child(label.into()),
        );

    if let Some(kbd) = shortcut {
        row = row.child(
            div()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg4))
                .whitespace_nowrap()
                .child(kbd),
        );
    }

    row
}

pub fn context_menu_nav_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    active: bool,
    danger: bool,
    palette: &'static ThemePalette,
    on_activate: Rc<dyn Fn(&mut Window, &mut App)>,
) -> Stateful<Div> {
    context_menu_item_base(id, label, shortcut, active, danger, palette, on_activate)
}

pub fn context_menu_item_styled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    active: bool,
    danger: bool,
    palette: &'static ThemePalette,
    on_activate: Rc<dyn Fn(&mut Window, &mut App)>,
) -> Stateful<Div> {
    let armed_key = Rc::new(std::cell::Cell::new(None::<&'static str>));
    let armed_down = Rc::clone(&armed_key);
    let armed_up = armed_key;
    let on_key_up = Rc::clone(&on_activate);
    context_menu_item_base(id, label, shortcut, active, danger, palette, on_activate)
        .focusable()
        .tab_index(0)
        .when(danger, |el| {
            el.focus(|s| s.bg(palette.tint_bg(palette.failed)))
        })
        .when(!danger, |el| {
            el.focus(|s| s.bg(rgb(palette.s2)).text_color(rgb(palette.fg)))
        })
        .on_key_down(move |ev: &gpui::KeyDownEvent, window, cx| {
            let key = match ev.keystroke.key.as_str() {
                "enter" => "enter",
                "space" => "space",
                _ => return,
            };
            if !ev.is_held {
                armed_down.set(Some(key));
            }
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_key_up(move |ev: &gpui::KeyUpEvent, window, cx| {
            let key = match ev.keystroke.key.as_str() {
                "enter" => "enter",
                "space" => "space",
                _ => return,
            };
            window.prevent_default();
            cx.stop_propagation();
            if armed_up.get() == Some(key) {
                armed_up.set(None);
                on_key_up(window, cx);
            }
        })
}

pub fn context_menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    context_menu_item_styled(
        id,
        label,
        shortcut,
        false,
        false,
        palette,
        Rc::new(on_click),
    )
}

#[allow(dead_code)]
pub fn context_menu_toggle_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut row = div()
        .id(id)
        .w_full()
        .flex_shrink_0()
        .min_h(px(component_size::CONTROL_SM))
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .text_color(if checked {
            rgb(palette.fg)
        } else {
            rgb(palette.fg2)
        })
        .hover(|s| s.bg(rgb(palette.s2)).text_color(rgb(palette.fg)))
        .active(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::NORMAL)
                .truncate()
                .child(label.into()),
        );
    if checked {
        row = row.child(
            div()
                .flex_shrink_0()
                .w(px(component_size::ICON_MD))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg3))
                .child("✓"),
        );
    }
    row
}

#[allow(dead_code)]
pub fn context_menu_human_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex_shrink_0()
        .min_h(px(component_size::CONTROL_SM))
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .text_color(rgb(palette.fg2))
        .hover(|s| s.bg(rgb(palette.s2)).text_color(rgb(palette.fg)))
        .active(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::NORMAL)
                .truncate()
                .child(label.into()),
        )
}

#[allow(dead_code)]
pub fn context_menu_danger_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    context_menu_item_styled(id, label, None, false, true, palette, Rc::new(on_click))
}

#[allow(dead_code)]
pub fn context_menu_disabled_item(
    label: impl Into<SharedString>,
    reason: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .min_h(px(component_size::CONTROL_SM))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .flex()
                .items_center()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.fg4))
                .truncate()
                .child(label.into()),
        )
        .child(
            div()
                .px(px(space::S2U))
                .pb(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .text_color(rgb(palette.fg4))
                .child(reason.into()),
        )
}

pub fn render_labeled_copy_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    copied_label: impl Into<SharedString>,
    copied: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(space::legacy::PX7))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(if copied {
            palette.tint_bg(palette.done)
        } else {
            transparent()
        })
        .hover(|s| s.bg(rgb(palette.s2)))
        .border_1()
        .border_color(if copied {
            palette.tint_border(palette.done)
        } else {
            transparent()
        })
        .text_size(px(type_scale::legacy::T10_5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if copied {
            rgb(palette.done)
        } else {
            rgb(palette.fg4)
        })
        .whitespace_nowrap()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(if copied {
            copied_label.into()
        } else {
            label.into()
        })
}

pub fn render_copy_chip(
    id: impl Into<ElementId>,
    copied: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    render_labeled_copy_chip(id, "복사", "✓ 복사됨", copied, palette, on_click)
}

pub type SelectableLinkClickHandler = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;

pub struct SelectableText {
    block_id: u64,
    styled: StyledText,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    links: Vec<(Range<usize>, String)>,
    on_click_link: Option<SelectableLinkClickHandler>,
}

impl SelectableText {
    pub fn new(
        block_id: u64,
        styled: StyledText,
        selection: SharedChatTextSelection,
        focus_handle: FocusHandle,
        theme_mode: ThemeMode,
    ) -> Self {
        Self {
            block_id,
            styled,
            selection,
            focus_handle,
            theme_mode,
            links: Vec::new(),
            on_click_link: None,
        }
    }

    pub fn with_links(
        mut self,
        links: Vec<(Range<usize>, String)>,
        on_click_link: Option<SelectableLinkClickHandler>,
    ) -> Self {
        self.links = links;
        self.on_click_link = on_click_link;
        self
    }
}

impl IntoElement for SelectableText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.styled.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.styled
            .prepaint(None, inspector_id, bounds, state, window, cx);
        let layout = self.styled.layout().clone();
        self.selection
            .borrow_mut()
            .register_block(self.block_id, layout);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);

        let layout = self.styled.layout().clone();
        let highlight_range = self
            .selection
            .borrow()
            .selection_range_for_block(self.block_id);
        if let Some(range) = highlight_range {
            let color = selection_highlight_color(self.theme_mode);
            for rect in compute_selection_rects(&layout, range) {
                window.paint_quad(fill(rect, color));
            }
        }

        self.styled
            .paint(None, inspector_id, bounds, &mut (), &mut (), window, cx);

        let current_view = window.current_view();
        let block_id = self.block_id;
        let selection_down = self.selection.clone();
        let focus_down = self.focus_handle.clone();
        let hitbox_down = hitbox.clone();
        let layout_down = layout.clone();
        let links_down = self.links.clone();

        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !hitbox_down.is_hovered(window)
            {
                return;
            }
            window.focus(&focus_down);
            let raw_offset = match layout_down.index_for_position(event.position) {
                Ok(ix) | Err(ix) => ix,
            };
            let hit_target = if event.click_count == 1 {
                layout_down
                    .index_for_position(event.position)
                    .ok()
                    .and_then(|offset| {
                        links_down
                            .iter()
                            .find(|(range, _)| offset >= range.start && offset < range.end)
                            .map(|(_, target)| target.clone())
                    })
            } else {
                None
            };
            let mut sel = selection_down.borrow_mut();
            sel.set_pressed_link(block_id, hit_target);
            match event.click_count {
                c if c >= 3 => sel.select_block(block_id),
                2 => sel.select_word_at(block_id, raw_offset),
                _ => sel.start_drag(block_id, raw_offset),
            }
            drop(sel);
            cx.stop_propagation();
            cx.notify(current_view);
        });

        if !self.links.is_empty()
            && let Some(on_click_link) = self.on_click_link.clone()
        {
            let links = self.links.clone();
            let hitbox_link = hitbox.clone();
            let layout_link = layout.clone();
            let selection_link = self.selection.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                let released_target = if hitbox_link.is_hovered(window) {
                    layout_link
                        .index_for_position(event.position)
                        .ok()
                        .and_then(|offset| {
                            links
                                .iter()
                                .find(|(range, _)| offset >= range.start && offset < range.end)
                                .map(|(_, target)| target.as_str())
                        })
                } else {
                    None
                };
                let clicked = selection_link
                    .borrow_mut()
                    .resolve_link_click_on_release(block_id, released_target);
                if let Some(target) = clicked {
                    on_click_link(&target, window, cx);
                    cx.stop_propagation();
                }
            });
        }

        let should_register_drag = {
            let mut sel = self.selection.borrow_mut();
            if sel.drag_listeners_registered {
                false
            } else {
                sel.drag_listeners_registered = true;
                true
            }
        };

        if should_register_drag {
            let selection_move = self.selection.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let mut sel = selection_move.borrow_mut();
                if !sel.is_dragging() {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    sel.finish_drag();
                    drop(sel);
                    cx.notify(current_view);
                    return;
                }
                if let Some(target) = sel.hit_test(event.position)
                    && sel.update_drag_to_pos(target)
                {
                    drop(sel);
                    cx.notify(current_view);
                }
            });

            let selection_up = self.selection.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                let mut sel = selection_up.borrow_mut();
                if !sel.is_dragging() {
                    return;
                }
                if let Some(target) = sel.hit_test(event.position) {
                    sel.update_drag_to_pos(target);
                }
                sel.finish_drag();
                drop(sel);
                cx.notify(current_view);
            });
        }
    }
}

fn compute_selection_rects(layout: &TextLayout, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let text = layout.text();
    let start = clamp_char_boundary(&text, range.start);
    let end = clamp_char_boundary(&text, range.end);
    if start >= end {
        return Vec::new();
    }

    let bounds = layout.bounds();
    let line_height = layout.line_height().max(px(space::legacy::PX1));
    let Some(start_pos) = layout.position_for_index(start) else {
        return vec![bounds];
    };
    let Some(end_pos) = layout.position_for_index(end) else {
        return vec![Bounds::new(
            start_pos,
            size(
                (bounds.right() - start_pos.x).max(px(space::S0_5U)),
                (bounds.bottom() - start_pos.y).max(line_height),
            ),
        )];
    };

    let same_line_eps = line_height * 0.5;
    if (end_pos.y - start_pos.y).abs() < same_line_eps {
        let x0 = start_pos.x.max(bounds.left());
        let x1 = end_pos.x.min(bounds.right()).max(x0 + px(space::S0_5U));
        return vec![Bounds::new(
            point(x0, start_pos.y),
            size(x1 - x0, line_height),
        )];
    }

    let mut rects = Vec::new();
    let first_x0 = start_pos.x.max(bounds.left());
    if bounds.right() > first_x0 + px(space::legacy::PX1) {
        rects.push(Bounds::new(
            point(first_x0, start_pos.y),
            size(bounds.right() - first_x0, line_height),
        ));
    }

    let mut y = start_pos.y + line_height;
    let max_lines = 2048usize;
    let mut guard = 0usize;
    while y + same_line_eps < end_pos.y && guard < max_lines {
        if bounds.size.width > px(space::legacy::PX1) {
            rects.push(Bounds::new(
                point(bounds.left(), y),
                size(bounds.size.width, line_height),
            ));
        }
        y += line_height;
        guard += 1;
    }

    let last_x1 = end_pos.x.min(bounds.right());
    if last_x1 > bounds.left() + px(space::legacy::PX1) {
        rects.push(Bounds::new(
            point(bounds.left(), end_pos.y),
            size(last_x1 - bounds.left(), line_height),
        ));
    }

    rects
}

fn block_offset_for_position(block: &RegisteredBlock, pos: Point<Pixels>) -> usize {
    if let Some(layout) = &block.layout {
        let raw = match layout.index_for_position(pos) {
            Ok(ix) | Err(ix) => ix,
        };
        return clamp_char_boundary(&block.text, raw);
    }

    let width = f32::from(block.bounds.size.width);
    if width <= 0.0 || block.text.is_empty() {
        return 0;
    }
    let frac = ((f32::from(pos.x - block.bounds.left())) / width).clamp(0.0, 1.0);
    let approx = (frac * block.text.len() as f32).round() as usize;
    clamp_char_boundary(&block.text, approx)
}

fn vertical_distance(bounds: Bounds<Pixels>, y: Pixels) -> f32 {
    if y < bounds.top() {
        f32::from(bounds.top() - y)
    } else if y > bounds.bottom() {
        f32::from(y - bounds.bottom())
    } else {
        0.0
    }
}

pub fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let clamped = offset.min(text.len());
    text.floor_char_boundary(clamped)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punct
    }
}

pub fn word_range_at(text: &str, byte_offset: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let clamped = clamp_char_boundary(text, byte_offset);
    let pivot = if clamped < text.len() {
        clamped
    } else {
        text.char_indices()
            .next_back()
            .map(|(ix, _)| ix)
            .unwrap_or(0)
    };
    let Some(pivot_char) = text[pivot..].chars().next() else {
        return 0..0;
    };
    let target = char_class(pivot_char);

    let mut start = pivot;
    for (ix, ch) in text[..pivot].char_indices().rev() {
        if char_class(ch) == target {
            start = ix;
        } else {
            break;
        }
    }

    let mut end = pivot + pivot_char.len_utf8();
    for (rel_ix, ch) in text[end..].char_indices() {
        if char_class(ch) == target {
            end = pivot + pivot_char.len_utf8() + rel_ix + ch.len_utf8();
        } else {
            break;
        }
    }

    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn single_block_forward_and_reverse_selection() {
        let mut sel = ChatTextSelection::default();
        sel.register_test_block(1, "Hello AgentFlow Desk", rect(10.0, 10.0, 200.0, 20.0));

        sel.start_drag(1, 6);
        assert!(sel.update_drag_to_pos(TextCursorPos {
            block_id: 1,
            offset: 15,
        }));
        sel.finish_drag();

        assert_eq!(sel.selection_range_for_block(1), Some(6..15));
        assert_eq!(sel.selected_text().as_deref(), Some("AgentFlow"));

        sel.start_drag(1, 15);
        assert!(sel.update_drag_to_pos(TextCursorPos {
            block_id: 1,
            offset: 6,
        }));
        sel.finish_drag();

        assert_eq!(sel.selection_range_for_block(1), Some(6..15));
        assert_eq!(sel.selected_text().as_deref(), Some("AgentFlow"));
    }

    #[test]
    fn multi_block_cross_paragraph_selection_forward_and_backward() {
        let mut sel = ChatTextSelection::default();
        sel.register_test_block(10, "첫 번째 문단입니다", rect(0.0, 0.0, 200.0, 20.0));
        sel.register_test_block(20, "두 번째 중간 문단", rect(0.0, 30.0, 200.0, 20.0));
        sel.register_test_block(30, "세 번째 마지막 문단", rect(0.0, 60.0, 200.0, 20.0));

        let start_off = "첫 ".len();
        let end_off = "세 번째".len();
        sel.start_drag(10, start_off);
        sel.update_drag_to_pos(TextCursorPos {
            block_id: 30,
            offset: end_off,
        });
        sel.finish_drag();

        assert_eq!(
            sel.selection_range_for_block(10),
            Some(start_off.."첫 번째 문단입니다".len())
        );
        assert_eq!(
            sel.selection_range_for_block(20),
            Some(0.."두 번째 중간 문단".len())
        );
        assert_eq!(sel.selection_range_for_block(30), Some(0..end_off));
        assert_eq!(
            sel.selected_text().as_deref(),
            Some("번째 문단입니다\n두 번째 중간 문단\n세 번째")
        );

        sel.start_drag(30, end_off);
        sel.update_drag_to_pos(TextCursorPos {
            block_id: 10,
            offset: start_off,
        });
        sel.finish_drag();

        assert_eq!(
            sel.selected_text().as_deref(),
            Some("번째 문단입니다\n두 번째 중간 문단\n세 번째")
        );
    }

    #[test]
    fn korean_utf8_char_boundary_safety_never_panics() {
        let mut sel = ChatTextSelection::default();
        let sample = "안녕하세요 한글 테스트";
        sel.register_test_block(1, sample, rect(0.0, 0.0, 180.0, 20.0));

        sel.start_drag(1, 1);
        sel.update_drag_to_pos(TextCursorPos {
            block_id: 1,
            offset: 7,
        });
        sel.finish_drag();

        let range = sel.selection_range_for_block(1).expect("range");
        assert!(sample.is_char_boundary(range.start));
        assert!(sample.is_char_boundary(range.end));
        assert_eq!(sel.selected_text().as_deref(), Some("안녕"));
    }

    #[test]
    fn double_click_word_boundaries_for_korean_ascii_and_punct() {
        let sample = "안녕하세요 world_123! 테스트";
        let w1 = word_range_at(sample, 4);
        assert_eq!(&sample[w1], "안녕하세요");

        let world_pos = sample.find("world").unwrap() + 2;
        let w2 = word_range_at(sample, world_pos);
        assert_eq!(&sample[w2], "world_123");

        let bang_pos = sample.find('!').unwrap();
        let w3 = word_range_at(sample, bang_pos);
        assert_eq!(&sample[w3], "!");

        let end_w = word_range_at(sample, sample.len());
        assert_eq!(&sample[end_w], "테스트");
    }

    #[test]
    fn hit_test_handles_vertical_gaps_and_margins_and_clear_resets() {
        let mut sel = ChatTextSelection::default();
        sel.register_test_block(2, "하단 블록", rect(20.0, 50.0, 100.0, 20.0));
        sel.register_test_block(1, "상단 블록", rect(20.0, 10.0, 100.0, 20.0));

        let above = sel.hit_test(point(px(40.0), px(2.0))).unwrap();
        assert_eq!(
            above,
            TextCursorPos {
                block_id: 1,
                offset: 0
            }
        );

        let below = sel.hit_test(point(px(40.0), px(95.0))).unwrap();
        assert_eq!(
            below,
            TextCursorPos {
                block_id: 2,
                offset: "하단 블록".len(),
            }
        );

        let gap_near_top = sel.hit_test(point(px(40.0), px(34.0))).unwrap();
        assert_eq!(
            gap_near_top,
            TextCursorPos {
                block_id: 1,
                offset: "상단 블록".len(),
            }
        );

        let gap_near_bottom = sel.hit_test(point(px(40.0), px(46.0))).unwrap();
        assert_eq!(
            gap_near_bottom,
            TextCursorPos {
                block_id: 2,
                offset: 0,
            }
        );

        sel.select_block(1);
        assert!(sel.has_selection());
        assert_eq!(sel.selected_text().as_deref(), Some("상단 블록"));
        sel.clear();
        assert!(!sel.has_selection());
        assert_eq!(sel.selected_text(), None);
        assert_eq!(sel.selection_range_for_block(1), None);
    }

    #[test]
    fn followup_excerpt_and_chat_search_handle_korean_and_truncation() {
        assert_eq!(
            excerpt_for_followup("  첫 줄\n   둘째   줄  ", 40),
            "> \"첫 줄 둘째 줄\"\n\n"
        );
        assert_eq!(
            excerpt_for_followup("가나다라마바사", 4),
            "> \"가나다라…\"\n\n"
        );
        assert_eq!(excerpt_for_followup("   ", 10), "");
        assert!(matches_chat_search("에이전트", "우리 에이전트 상태"));
        assert!(matches_chat_search("agent", "AgentFlow Desk"));
        assert!(!matches_chat_search("없는단어", "AgentFlow Desk"));
        assert!(matches_chat_search("   ", "anything"));
    }

    #[test]
    fn pressed_link_survives_repaint_and_cancels_on_drag_or_mismatch() {
        let mut sel = ChatTextSelection::default();
        sel.register_test_block(10, "근거 보기", rect(0.0, 0.0, 120.0, 20.0));

        sel.set_pressed_link(10, Some("https://docs.example.org/spec".to_string()));
        sel.start_drag(10, 2);
        sel.begin_frame();
        sel.register_test_block(10, "근거 보기", rect(0.0, 0.0, 120.0, 20.0));
        sel.finish_drag();
        assert_eq!(
            sel.resolve_link_click_on_release(10, Some("https://docs.example.org/spec"))
                .as_deref(),
            Some("https://docs.example.org/spec")
        );
        assert_eq!(
            sel.resolve_link_click_on_release(10, Some("https://docs.example.org/spec")),
            None
        );

        sel.set_pressed_link(10, Some("https://docs.example.org/spec".to_string()));
        sel.start_drag(10, 2);
        sel.begin_frame();
        sel.register_test_block(10, "근거 보기", rect(0.0, 0.0, 120.0, 20.0));
        assert_eq!(
            sel.resolve_link_click_on_release(10, Some("https://docs.example.org/spec"))
                .as_deref(),
            Some("https://docs.example.org/spec")
        );
        assert!(!sel.is_dragging());

        sel.set_pressed_link(10, Some("https://docs.example.org/spec".to_string()));
        sel.start_drag(10, 0);
        assert!(sel.update_drag_to_pos(TextCursorPos {
            block_id: 10,
            offset: 6,
        }));
        assert_eq!(
            sel.resolve_link_click_on_release(10, Some("https://docs.example.org/spec")),
            None
        );

        sel.clear();
        sel.set_pressed_link(10, Some("https://docs.example.org/a".to_string()));
        sel.start_drag(10, 0);
        assert_eq!(
            sel.resolve_link_click_on_release(10, Some("https://docs.example.org/b")),
            None
        );
        assert_eq!(
            sel.resolve_link_click_on_release(10, Some("https://docs.example.org/a")),
            None
        );
    }
}
