use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Task, Window, anchored, canvas,
    deferred, div, fill, point, px, rgb, rgba, size,
};

use crate::icons::IconName;
use crate::theme::{ThemeMode, ThemePalette, popover_surface_flat, radius, turn_rail};
use crate::turn_bookmarks::{BookmarkScope, BookmarkTarget, BookmarkToggleOutcome};
use crate::ui_components::render_icon_button_sm;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRailRole {
    User,
    Assistant,
    Tool,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRailItemMeta {
    pub thread_id: Option<String>,
    pub turn_id: Option<String>,
    pub role: TurnRailRole,
    pub streaming: bool,
    pub attachment_label: Option<String>,
    pub sender: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRailEntry {
    pub id: String,
    pub scope: BookmarkScope,
    pub target: BookmarkTarget,
    pub anchor_item_id: String,
    pub visible_index: usize,
    pub title: String,
    pub preview: String,
    pub streaming: bool,
    pub bookmarked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailLayoutMode {
    Hidden,
    TickRailWithFloatingOverlay,
    SideBySide,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailGeometry {
    pub mode: RailLayoutMode,
    pub rail_x: f32,
    pub card_x: f32,
    pub card_width: f32,
    pub card_height: f32,
    pub preview_lines: usize,
    pub slot_top: f32,
    pub slot_span: f32,
    pub slot_count: usize,
    pub hit_top: f32,
    pub hit_height: f32,
    pub has_more_y: Option<f32>,
    pub back_button_y: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailRange {
    pub start: usize,
    pub end: usize,
}

impl RailRange {
    pub fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotView {
    pub slot_index: usize,
    pub start: usize,
    pub end: usize,
    pub representative_idx: usize,
    pub representative_id: String,
    pub center_y: f32,
    pub is_active: bool,
    pub is_explored: bool,
    pub wave_length: f32,
    pub thickness: f32,
    pub opacity: f32,
    pub has_bookmark: bool,
    pub has_streaming: bool,
}

impl SlotView {
    pub fn is_bucket(&self) -> bool {
        self.end.saturating_sub(self.start) > 1
    }
}

pub fn resolve_layout_mode(
    viewport_width: f32,
    viewport_height: f32,
    left_gutter: f32,
    reading_left: f32,
    turn_count: usize,
    has_more_before: bool,
    is_expanded: bool,
) -> RailLayoutMode {
    compute_rail_layout(
        viewport_width,
        viewport_height,
        left_gutter,
        reading_left,
        turn_count,
        has_more_before,
        is_expanded,
    )
    .map_or(RailLayoutMode::Hidden, |geom| geom.mode)
}

pub fn sanitize_rail_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut prev_ws = true;
    let mut count = 0usize;
    let mut truncated = false;
    for ch in raw.chars() {
        if ch.is_control() && ch != '\n' && ch != '\r' && ch != '\t' {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_ws {
                if count + 1 >= max_chars {
                    truncated = true;
                    break;
                }
                out.push(' ');
                count += 1;
                prev_ws = true;
            }
            continue;
        }
        if count >= max_chars {
            truncated = true;
            break;
        }
        out.push(ch);
        count += 1;
        prev_ws = false;
    }
    let trimmed = out.trim_end();
    if truncated && !trimmed.is_empty() {
        let mut s = trimmed.to_string();
        s.push('…');
        s
    } else {
        trimmed.to_string()
    }
}

pub fn compute_rail_layout(
    viewport_width: f32,
    viewport_height: f32,
    left_gutter: f32,
    reading_left: f32,
    turn_count: usize,
    has_more_before: bool,
    is_expanded: bool,
) -> Option<RailGeometry> {
    if turn_count <= 1
        || viewport_width < turn_rail::RAIL_ONLY_VIEWPORT_MIN
        || viewport_height < turn_rail::MIN_VIEWPORT_HEIGHT
    {
        return None;
    }
    let gutter = (reading_left - left_gutter).floor().max(0.0);
    if gutter < turn_rail::RAIL_ONLY_GUTTER_MIN {
        return None;
    }
    let (preview_lines, card_height) = if viewport_height >= turn_rail::THREE_LINE_VIEWPORT_MIN {
        (3, turn_rail::THREE_LINE_CARD_HEIGHT)
    } else {
        (2, turn_rail::TWO_LINE_CARD_HEIGHT)
    };
    let (mode, rail_x, card_x, card_width) = if viewport_width
        >= turn_rail::SIDE_BY_SIDE_VIEWPORT_MIN
        && gutter >= turn_rail::SIDE_BY_SIDE_GUTTER_MIN
    {
        let width = (gutter - turn_rail::SIDE_BY_SIDE_RESERVE).min(turn_rail::CARD_MAX_WIDTH);
        let x = left_gutter + gutter
            - width
            - turn_rail::CARD_OFFSET_FROM_RAIL
            - turn_rail::OUTER_MARGIN;
        (
            RailLayoutMode::SideBySide,
            x,
            x + turn_rail::CARD_OFFSET_FROM_RAIL,
            width,
        )
    } else {
        let x = left_gutter + turn_rail::OUTER_MARGIN;
        let cx = x + turn_rail::FLOAT_OVERLAY_LEFT_OFFSET;
        let max_overlay_width =
            (viewport_width - cx - turn_rail::OUTER_MARGIN).max(turn_rail::CARD_MIN_WIDTH);
        let width = turn_rail::CARD_MIN_WIDTH.min(max_overlay_width);
        (RailLayoutMode::TickRailWithFloatingOverlay, x, cx, width)
    };

    let (top_inset, has_more_y, back_button_y) = if is_expanded {
        (
            turn_rail::SAFE_VERTICAL_MARGIN + turn_rail::BACK_BUTTON_HEIGHT,
            None,
            Some(turn_rail::SAFE_VERTICAL_MARGIN),
        )
    } else if has_more_before {
        (
            turn_rail::SAFE_VERTICAL_MARGIN + turn_rail::HAS_MORE_HEIGHT,
            Some(turn_rail::SAFE_VERTICAL_MARGIN),
            None,
        )
    } else {
        (turn_rail::SAFE_VERTICAL_MARGIN, None, None)
    };

    let available = (viewport_height - turn_rail::SAFE_VERTICAL_MARGIN - top_inset).max(0.0);
    if available < turn_rail::MIN_SLOT_STEP {
        return None;
    }

    let (slot_count, slot_top, slot_span) = if turn_count <= turn_rail::SHORT_CLUSTER_MAX_COUNT {
        let step = turn_rail::SHORT_SLOT_MAX_STEP.min(available / turn_count as f32);
        let span = step * turn_count as f32;
        let top = top_inset + (available - span) * 0.5;
        (turn_count, top, span)
    } else {
        let cap = turn_count.min(turn_rail::MAX_SLOTS);
        let max_by_height = (available / turn_rail::MIN_SLOT_STEP).floor().max(1.0) as usize;
        (cap.min(max_by_height), top_inset, available)
    };

    let (hit_top, hit_height) = if slot_span < turn_rail::MIN_HIT_HEIGHT {
        let center = slot_top + slot_span * 0.5;
        let expanded_top = (center - turn_rail::MIN_HIT_HEIGHT * 0.5).clamp(
            top_inset,
            (viewport_height - turn_rail::MIN_HIT_HEIGHT).max(top_inset),
        );
        (expanded_top, turn_rail::MIN_HIT_HEIGHT)
    } else {
        (slot_top, slot_span)
    };

    Some(RailGeometry {
        mode,
        rail_x,
        card_x,
        card_width,
        card_height,
        preview_lines,
        slot_top,
        slot_span,
        slot_count,
        hit_top,
        hit_height,
        has_more_y,
        back_button_y,
    })
}

pub fn slot_index_for_y(y: f32, slot_top: f32, slot_span: f32, slot_count: usize) -> Option<usize> {
    if slot_count == 0 || slot_span <= 0.0 {
        return None;
    }
    let ratio = (y - slot_top) / slot_span;
    let raw = (ratio * slot_count as f32).floor();
    Some(raw.clamp(0.0, (slot_count - 1) as f32) as usize)
}

pub fn bucket_range_for_slot(range: RailRange, slot_index: usize, slot_count: usize) -> RailRange {
    let n = range.len();
    if n == 0 || slot_count == 0 {
        return RailRange {
            start: range.start,
            end: range.start,
        };
    }
    let start_off = (slot_index * n) / slot_count;
    let end_off = ((slot_index + 1) * n) / slot_count;
    RailRange {
        start: range.start + start_off,
        end: (range.start + end_off)
            .max(range.start + start_off + 1)
            .min(range.end),
    }
}

pub fn slot_index_for_turn(
    range: RailRange,
    turn_index: usize,
    slot_count: usize,
) -> Option<usize> {
    if turn_index < range.start || turn_index >= range.end || slot_count == 0 {
        return None;
    }
    let n = range.len();
    let rel = turn_index - range.start;
    let raw = ((rel + 1) * slot_count).div_ceil(n);
    Some(raw.saturating_sub(1).min(slot_count - 1))
}

pub fn fisheye_wave_length(distance: usize) -> f32 {
    turn_rail::TICK_WAVE[distance.min(turn_rail::TICK_WAVE.len() - 1)]
}

pub fn fisheye_wave_opacity(length: f32) -> f32 {
    let base = turn_rail::TICK_BASE_LENGTH;
    let peak = turn_rail::TICK_WAVE[0];
    if peak <= base {
        return turn_rail::TICK_FULL_OPACITY;
    }
    let t = ((length - base) / (peak - base)).clamp(0.0, 1.0);
    turn_rail::TICK_IDLE_OPACITY + (turn_rail::TICK_FULL_OPACITY - turn_rail::TICK_IDLE_OPACITY) * t
}

pub fn point_in_hover_bridge_triangle(
    point_now: (f32, f32),
    origin: (f32, f32),
    card_left_x: f32,
    card_top_y: f32,
    card_bottom_y: f32,
) -> bool {
    if point_now.0 <= origin.0 || point_now.0 > card_left_x {
        return false;
    }
    let sign = |p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)| -> f32 {
        (p1.0 - p3.0) * (p2.1 - p3.1) - (p2.0 - p3.0) * (p1.1 - p3.1)
    };
    let a = origin;
    let b = (card_left_x, card_top_y);
    let c = (card_left_x, card_bottom_y);
    let d1 = sign(point_now, a, b);
    let d2 = sign(point_now, b, c);
    let d3 = sign(point_now, c, a);
    let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(has_neg && has_pos)
}

pub fn card_top_for_center(center_y: f32, card_height: f32, viewport_height: f32) -> f32 {
    let min_top = turn_rail::SAFE_VERTICAL_MARGIN;
    let max_top = (viewport_height - turn_rail::SAFE_VERTICAL_MARGIN - card_height).max(min_top);
    (center_y - card_height * 0.5).clamp(min_top, max_top)
}

pub fn build_slots(
    entries: &[TurnRailEntry],
    range: RailRange,
    geom: &RailGeometry,
    active_id: Option<&str>,
    explored_slot: Option<usize>,
) -> Vec<SlotView> {
    if range.is_empty() || geom.slot_count == 0 {
        return Vec::new();
    }
    let step = geom.slot_span / geom.slot_count as f32;
    let mut slots = Vec::with_capacity(geom.slot_count);
    for slot_index in 0..geom.slot_count {
        let bucket = bucket_range_for_slot(range, slot_index, geom.slot_count);
        let slice = &entries[bucket.start..bucket.end];
        let mut active_rel = None;
        let mut last_bookmark_rel = None;
        let mut has_bookmark = false;
        let mut has_streaming = false;
        for (rel, entry) in slice.iter().enumerate() {
            if active_id == Some(entry.id.as_str()) {
                active_rel = Some(rel);
            }
            if entry.bookmarked {
                has_bookmark = true;
                last_bookmark_rel = Some(rel);
            }
            if entry.streaming {
                has_streaming = true;
            }
        }
        let rep_rel = active_rel.or(last_bookmark_rel).unwrap_or(slice.len() / 2);
        let representative_idx = bucket.start + rep_rel;
        let representative_id = entries[representative_idx].id.clone();
        let is_active = active_rel.is_some();
        let is_explored = explored_slot == Some(slot_index);

        let (mut wave_length, mut opacity, mut thickness) = if let Some(h) = explored_slot {
            let d = slot_index.abs_diff(h);
            let len = fisheye_wave_length(d);
            let op = fisheye_wave_opacity(len);
            let th = if d == 0 {
                turn_rail::TICK_ACTIVE_THICKNESS
            } else {
                turn_rail::TICK_IDLE_THICKNESS
            };
            (len, op, th)
        } else {
            (
                turn_rail::TICK_BASE_LENGTH,
                turn_rail::TICK_IDLE_OPACITY,
                turn_rail::TICK_IDLE_THICKNESS,
            )
        };
        if is_active {
            wave_length = wave_length.max(turn_rail::TICK_ACTIVE_MIN_LENGTH);
            opacity = turn_rail::TICK_FULL_OPACITY;
            thickness = turn_rail::TICK_ACTIVE_THICKNESS;
        }
        let center_y = geom.slot_top + (slot_index as f32 + 0.5) * step;
        slots.push(SlotView {
            slot_index,
            start: bucket.start,
            end: bucket.end,
            representative_idx,
            representative_id,
            center_y,
            is_active,
            is_explored,
            wave_length,
            thickness,
            opacity,
            has_bookmark,
            has_streaming,
        });
    }
    slots
}

pub fn format_slot_heading(slot: &SlotView, entry_title: &str) -> String {
    if slot.is_bucket() {
        format!(
            "{}–{} · {}  {}",
            slot.start + 1,
            slot.end,
            slot.representative_idx + 1,
            entry_title
        )
    } else {
        entry_title.to_string()
    }
}

pub type JumpHandler = Arc<dyn Fn(TurnRailEntry, &mut Window, &mut gpui::App) + 'static>;
pub type ToggleBookmarkHandler =
    Arc<dyn Fn(TurnRailEntry, &mut gpui::App) -> Result<BookmarkToggleOutcome, String> + 'static>;

pub struct TurnJumpRail {
    focus_handle: FocusHandle,
    entries: Vec<TurnRailEntry>,
    has_more_before: bool,
    active_id: Option<String>,
    explored_slot: Option<usize>,
    explored_id: Option<String>,
    range_stack: Vec<RailRange>,
    pressed_slot: Option<usize>,
    pressed_id: Option<String>,
    pointer_in_rail: bool,
    pointer_in_bridge: bool,
    pointer_in_card: bool,
    card_focused: bool,
    keyboard_exploring: bool,
    await_pointer_move_after_expand: bool,
    last_pointer_local: Option<(f32, f32)>,
    bridge_origin: Option<(f32, f32)>,
    leave_task: Option<Task<()>>,
    viewport_bounds: Option<Bounds<Pixels>>,
    last_geometry: Option<RailGeometry>,
    status_feedback: Option<&'static str>,
    on_jump: Option<JumpHandler>,
    on_toggle_bookmark: Option<ToggleBookmarkHandler>,
}

impl Focusable for TurnJumpRail {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TurnJumpRail {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            entries: Vec::new(),
            has_more_before: false,
            active_id: None,
            explored_slot: None,
            explored_id: None,
            range_stack: Vec::new(),
            pressed_slot: None,
            pressed_id: None,
            pointer_in_rail: false,
            pointer_in_bridge: false,
            pointer_in_card: false,
            card_focused: false,
            keyboard_exploring: false,
            await_pointer_move_after_expand: false,
            last_pointer_local: None,
            bridge_origin: None,
            leave_task: None,
            viewport_bounds: None,
            last_geometry: None,
            status_feedback: None,
            on_jump: None,
            on_toggle_bookmark: None,
        }
    }

    pub fn set_handlers(
        &mut self,
        on_jump: JumpHandler,
        on_toggle_bookmark: ToggleBookmarkHandler,
    ) {
        self.on_jump = Some(on_jump);
        self.on_toggle_bookmark = Some(on_toggle_bookmark);
    }

    pub fn set_viewport_bounds(&mut self, bounds: Bounds<Pixels>) {
        self.viewport_bounds = Some(bounds);
    }

    pub fn sync_data_quiet(
        &mut self,
        entries: Vec<TurnRailEntry>,
        has_more_before: bool,
        active_id: Option<String>,
    ) -> bool {
        let len_changed = self.entries.len() != entries.len();
        let data_changed = self.entries != entries
            || self.has_more_before != has_more_before
            || self.active_id != active_id;
        if !data_changed {
            return false;
        }
        let prev_explored_id = self.explored_id.clone();
        self.entries = entries;
        self.has_more_before = has_more_before;
        self.active_id = active_id;
        if self.entries.len() <= 1 || len_changed {
            self.range_stack
                .retain(|r| r.end <= self.entries.len() && r.start < r.end);
        }
        let should_close = prev_explored_id
            .is_some_and(|id| !self.entries.iter().any(|e| e.id == id))
            || self.entries.len() <= 1;
        if should_close {
            self.leave_task = None;
            self.explored_slot = None;
            self.explored_id = None;
            self.pressed_slot = None;
            self.pressed_id = None;
            self.pointer_in_rail = false;
            self.pointer_in_bridge = false;
            self.pointer_in_card = false;
            self.card_focused = false;
            self.keyboard_exploring = false;
            self.await_pointer_move_after_expand = false;
            self.bridge_origin = None;
            self.status_feedback = None;
        }
        true
    }

    pub fn sync_data(
        &mut self,
        entries: Vec<TurnRailEntry>,
        has_more_before: bool,
        active_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sync_data_quiet(entries, has_more_before, active_id) {
            cx.notify();
        }
    }

    pub fn clear_state(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        self.has_more_before = false;
        self.active_id = None;
        self.range_stack.clear();
        self.close_immediately(cx);
    }

    pub fn close_immediately(&mut self, cx: &mut Context<Self>) {
        self.leave_task = None;
        let had = self.explored_slot.is_some()
            || self.explored_id.is_some()
            || self.pointer_in_rail
            || self.pointer_in_bridge
            || self.pointer_in_card
            || self.keyboard_exploring
            || self.status_feedback.is_some();
        self.explored_slot = None;
        self.explored_id = None;
        self.pressed_slot = None;
        self.pressed_id = None;
        self.pointer_in_rail = false;
        self.pointer_in_bridge = false;
        self.pointer_in_card = false;
        self.card_focused = false;
        self.keyboard_exploring = false;
        self.await_pointer_move_after_expand = false;
        self.bridge_origin = None;
        self.status_feedback = None;
        if had {
            cx.notify();
        }
    }

    pub fn mark_bookmark_state(
        &mut self,
        entry_id: &str,
        bookmarked: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == entry_id) {
            if entry.bookmarked != bookmarked {
                entry.bookmarked = bookmarked;
                cx.notify();
            }
        }
    }

    fn current_range(&self) -> RailRange {
        self.range_stack.last().copied().unwrap_or(RailRange {
            start: 0,
            end: self.entries.len(),
        })
    }

    fn cancel_leave_timer(&mut self) {
        self.leave_task = None;
    }

    fn schedule_leave_close(&mut self, cx: &mut Context<Self>) {
        if self.pointer_in_rail
            || self.pointer_in_bridge
            || self.pointer_in_card
            || self.card_focused
            || self.keyboard_exploring
        {
            return;
        }
        self.leave_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(turn_rail::LEAVE_GRACE).await;
            let _ = this.update(cx, |rail, cx| {
                if !rail.pointer_in_rail
                    && !rail.pointer_in_bridge
                    && !rail.pointer_in_card
                    && !rail.card_focused
                    && !rail.keyboard_exploring
                {
                    rail.close_immediately(cx);
                }
            });
        }));
    }

    fn compute_geometry(&self, viewport: Bounds<Pixels>) -> Option<RailGeometry> {
        let vw: f32 = viewport.size.width.into();
        let vh: f32 = viewport.size.height.into();
        let reading_left = ((vw - turn_rail::READING_COLUMN_WIDTH) * 0.5).max(0.0);
        let range = self.current_range();
        let is_expanded = !self.range_stack.is_empty();
        compute_rail_layout(
            vw,
            vh,
            0.0,
            reading_left,
            range.len(),
            self.has_more_before,
            is_expanded,
        )
    }

    fn current_slots(&self, geom: &RailGeometry) -> Vec<SlotView> {
        build_slots(
            &self.entries,
            self.current_range(),
            geom,
            self.active_id.as_deref(),
            self.explored_slot,
        )
    }

    fn handle_rail_mouse_move(
        &mut self,
        local_pos: (f32, f32),
        geom: &RailGeometry,
        cx: &mut Context<Self>,
    ) {
        self.cancel_leave_timer();
        self.pointer_in_rail = true;
        self.keyboard_exploring = false;
        if self.await_pointer_move_after_expand {
            if self.last_pointer_local.is_some_and(|prev| {
                (prev.0 - local_pos.0).abs() < 1.0 && (prev.1 - local_pos.1).abs() < 1.0
            }) {
                return;
            }
            self.await_pointer_move_after_expand = false;
        }

        if let (Some(explored_slot), Some(origin)) = (self.explored_slot, self.bridge_origin) {
            let slots = self.current_slots(geom);
            if let Some(slot) = slots.get(explored_slot) {
                let vh = self
                    .viewport_bounds
                    .map(|b| f32::from(b.size.height))
                    .unwrap_or(turn_rail::MIN_VIEWPORT_HEIGHT);
                let card_top = card_top_for_center(slot.center_y, geom.card_height, vh);
                if point_in_hover_bridge_triangle(
                    local_pos,
                    origin,
                    geom.card_x,
                    card_top,
                    card_top + geom.card_height,
                ) {
                    self.last_pointer_local = Some(local_pos);
                    return;
                }
            }
        }

        self.last_pointer_local = Some(local_pos);
        let Some(slot_ix) =
            slot_index_for_y(local_pos.1, geom.slot_top, geom.slot_span, geom.slot_count)
        else {
            return;
        };
        if self.explored_slot == Some(slot_ix) {
            return;
        }
        let range = self.current_range();
        let bucket = bucket_range_for_slot(range, slot_ix, geom.slot_count);
        let slots = build_slots(
            &self.entries,
            range,
            geom,
            self.active_id.as_deref(),
            Some(slot_ix),
        );
        self.explored_slot = Some(slot_ix);
        self.explored_id = slots
            .get(slot_ix)
            .map(|s| s.representative_id.clone())
            .or_else(|| self.entries.get(bucket.start).map(|e| e.id.clone()));
        self.bridge_origin = Some(local_pos);
        self.status_feedback = None;
        cx.notify();
    }

    fn handle_rail_click_release(
        &mut self,
        slot_ix: usize,
        geom: &RailGeometry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slots = self.current_slots(geom);
        let Some(slot) = slots.get(slot_ix).cloned() else {
            return;
        };
        let same_target = self.pressed_slot == Some(slot_ix)
            && self.pressed_id.as_deref() == Some(slot.representative_id.as_str());
        self.pressed_slot = None;
        self.pressed_id = None;
        if !same_target {
            return;
        }
        if slot.is_bucket() {
            self.range_stack.push(RailRange {
                start: slot.start,
                end: slot.end,
            });
            self.explored_slot = None;
            self.explored_id = None;
            self.bridge_origin = None;
            self.await_pointer_move_after_expand = true;
            cx.notify();
            return;
        }
        if let Some(entry) = self.entries.get(slot.representative_idx).cloned() {
            self.range_stack.clear();
            self.close_immediately(cx);
            if let Some(on_jump) = self.on_jump.clone() {
                on_jump(entry, window, cx);
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.entries.len() <= 1 {
            return;
        }
        let key = event.keystroke.key.as_str();
        let current_idx = self
            .explored_id
            .as_deref()
            .and_then(|id| self.entries.iter().position(|e| e.id == id))
            .or_else(|| {
                self.active_id
                    .as_deref()
                    .and_then(|id| self.entries.iter().position(|e| e.id == id))
            })
            .unwrap_or(self.entries.len().saturating_sub(1));

        let next_idx = match key {
            "up" => Some(current_idx.saturating_sub(1)),
            "down" => Some((current_idx + 1).min(self.entries.len() - 1)),
            "home" => Some(0),
            "end" => Some(self.entries.len() - 1),
            "enter" | "space" => {
                if let Some(entry) = self.entries.get(current_idx).cloned() {
                    self.range_stack.clear();
                    self.close_immediately(cx);
                    if let Some(on_jump) = self.on_jump.clone() {
                        on_jump(entry, window, cx);
                    }
                    cx.stop_propagation();
                }
                return;
            }
            "escape" => {
                if self.range_stack.pop().is_some() {
                    self.explored_slot = None;
                    self.explored_id = None;
                    cx.notify();
                } else {
                    self.close_immediately(cx);
                }
                cx.stop_propagation();
                return;
            }
            _ => None,
        };
        if let Some(idx) = next_idx {
            self.cancel_leave_timer();
            self.keyboard_exploring = true;
            let range = self.current_range();
            if idx < range.start || idx >= range.end {
                self.range_stack.clear();
            }
            let active_range = self.current_range();
            if let Some(geom) = self.last_geometry {
                self.explored_slot = slot_index_for_turn(active_range, idx, geom.slot_count);
            }
            self.explored_id = self.entries.get(idx).map(|e| e.id.clone());
            self.status_feedback = None;
            cx.stop_propagation();
            cx.notify();
        }
    }
}

pub fn render_turn_jump_rail(
    rail: &Entity<TurnJumpRail>,
    theme_mode: ThemeMode,
    viewport_bounds: Bounds<Pixels>,
    cx: &mut gpui::App,
) -> Option<AnyElement> {
    let palette = ThemePalette::for_mode(theme_mode);
    let geom = {
        rail.update(cx, |this, _| {
            this.set_viewport_bounds(viewport_bounds);
        });
        let g = rail.read(cx).compute_geometry(viewport_bounds)?;
        rail.update(cx, |this, _| {
            this.last_geometry = Some(g);
        });
        g
    };

    let (
        slots,
        explored_slot,
        explored_entry,
        is_expanded,
        has_more_before,
        focus_handle,
        status_feedback,
    ) = {
        let state = rail.read(cx);
        let slots = state.current_slots(&geom);
        let explored = state.explored_slot.and_then(|ix| slots.get(ix).cloned());
        let entry = explored
            .as_ref()
            .and_then(|slot| state.entries.get(slot.representative_idx).cloned());
        (
            slots,
            state.explored_slot,
            entry,
            !state.range_stack.is_empty(),
            state.has_more_before,
            state.focus_handle.clone(),
            state.status_feedback,
        )
    };

    let vh: f32 = viewport_bounds.size.height.into();
    let origin_x: f32 = viewport_bounds.origin.x.into();
    let origin_y: f32 = viewport_bounds.origin.y.into();

    let rail_tick_color = Hsla::from(rgb(palette.text_primary));
    let slots_for_paint = slots.clone();
    let paint_top = geom.hit_top;

    let rail_canvas = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let bx: f32 = bounds.origin.x.into();
            let by: f32 = bounds.origin.y.into();
            for slot in &slots_for_paint {
                let tick_y = by + (slot.center_y - paint_top) - slot.thickness * 0.5;
                let mut color = rail_tick_color;
                color.a = slot.opacity;
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(bx + turn_rail::TICK_OFFSET_X), px(tick_y)),
                        size(px(slot.wave_length), px(slot.thickness)),
                    ),
                    color,
                ));
                if slot.has_bookmark {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(
                                px(bx + turn_rail::BOOKMARK_MARKER_CENTER_X
                                    - turn_rail::BOOKMARK_MARKER_WIDTH * 0.5),
                                px(by + (slot.center_y - paint_top)
                                    - turn_rail::BOOKMARK_MARKER_HEIGHT * 0.5),
                            ),
                            size(
                                px(turn_rail::BOOKMARK_MARKER_WIDTH),
                                px(turn_rail::BOOKMARK_MARKER_HEIGHT),
                            ),
                        ),
                        rail_tick_color,
                    ));
                }
                if slot.has_streaming {
                    let mut dot_color = Hsla::from(rgb(palette.running));
                    dot_color.a = turn_rail::TICK_FULL_OPACITY;
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(
                                    px(bx + turn_rail::STREAMING_DOT_CENTER_X
                                        - turn_rail::STREAMING_DOT_SIZE * 0.5),
                                    px(by + (slot.center_y - paint_top)
                                        - turn_rail::STREAMING_DOT_SIZE * 0.5),
                                ),
                                size(
                                    px(turn_rail::STREAMING_DOT_SIZE),
                                    px(turn_rail::STREAMING_DOT_SIZE),
                                ),
                            ),
                            dot_color,
                        )
                        .corner_radii(px(radius::PILL)),
                    );
                }
            }
        },
    )
    .size_full();

    let rail_hit_x = geom.rail_x;
    let rail_for_move = rail.clone();
    let rail_for_down = rail.clone();
    let rail_for_up = rail.clone();
    let rail_for_hover = rail.clone();
    let rail_for_key = rail.clone();
    let geom_copy = geom;
    let viewport_origin = viewport_bounds.origin;

    let hit_strip = div()
        .id("turn-jump-rail-strip")
        .track_focus(&focus_handle)
        .tab_index(0)
        .absolute()
        .left(px(rail_hit_x))
        .top(px(geom.hit_top))
        .w(px(turn_rail::HIT_WIDTH))
        .h(px(geom.hit_height))
        .cursor_pointer()
        .focus(|s| {
            s.border(px(turn_rail::CARD_FOCUS_BORDER))
                .border_color(rgb(palette.ring))
                .rounded(px(radius::SM))
        })
        .on_key_down(move |event, window, cx| {
            rail_for_key.update(cx, |this, cx| this.handle_key_down(event, window, cx));
        })
        .on_hover(move |hovered, _window, cx| {
            let hovered = *hovered;
            rail_for_hover.update(cx, |this, cx| {
                this.pointer_in_rail = hovered;
                if hovered {
                    this.cancel_leave_timer();
                } else {
                    this.schedule_leave_close(cx);
                }
            });
        })
        .on_mouse_move(move |event: &MouseMoveEvent, _window, cx| {
            let local_x = f32::from(event.position.x - viewport_origin.x);
            let local_y = f32::from(event.position.y - viewport_origin.y);
            rail_for_move.update(cx, |this, cx| {
                this.handle_rail_mouse_move((local_x, local_y), &geom_copy, cx);
            });
        })
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let local_y = f32::from(event.position.y - viewport_origin.y);
                rail_for_down.update(cx, |this, _cx| {
                    let slot_ix = slot_index_for_y(
                        local_y,
                        geom_copy.slot_top,
                        geom_copy.slot_span,
                        geom_copy.slot_count,
                    );
                    this.pressed_slot = slot_ix;
                    this.pressed_id = slot_ix.and_then(|ix| {
                        this.current_slots(&geom_copy)
                            .get(ix)
                            .map(|s| s.representative_id.clone())
                    });
                });
            },
        )
        .on_mouse_up(
            MouseButton::Left,
            move |event: &MouseUpEvent, window, cx| {
                cx.stop_propagation();
                let local_y = f32::from(event.position.y - viewport_origin.y);
                if let Some(slot_ix) = slot_index_for_y(
                    local_y,
                    geom_copy.slot_top,
                    geom_copy.slot_span,
                    geom_copy.slot_count,
                ) {
                    rail_for_up.update(cx, |this, cx| {
                        this.handle_rail_click_release(slot_ix, &geom_copy, window, cx);
                    });
                }
            },
        )
        .child(rail_canvas);

    let mut wrapper = div()
        .id("turn-jump-rail-root")
        .absolute()
        .inset_0()
        .child(hit_strip);

    if is_expanded {
        if let Some(back_y) = geom.back_button_y {
            let rail_for_back = rail.clone();
            wrapper = wrapper.child(
                div()
                    .id("turn-jump-rail-back")
                    .absolute()
                    .left(px(geom.rail_x))
                    .top(px(back_y))
                    .w(px(turn_rail::HIT_WIDTH))
                    .h(px(turn_rail::BACK_BUTTON_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::SM))
                    .bg(rgba(palette.sel))
                    .cursor_pointer()
                    .text_color(rgb(palette.text_primary))
                    .text_size(px(turn_rail::CARD_BODY_SIZE))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        rail_for_back.update(cx, |this, cx| {
                            this.range_stack.pop();
                            this.explored_slot = None;
                            this.explored_id = None;
                            cx.notify();
                        });
                    })
                    .child("‹"),
            );
        }
    } else if has_more_before {
        if let Some(more_y) = geom.has_more_y {
            let dot = || {
                div()
                    .size(px(turn_rail::MORE_DOT_SIZE))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.text_tertiary))
            };
            wrapper = wrapper.child(
                div()
                    .id("turn-jump-rail-more")
                    .absolute()
                    .left(px(geom.rail_x))
                    .top(px(more_y))
                    .w(px(turn_rail::HIT_WIDTH))
                    .h(px(turn_rail::HAS_MORE_HEIGHT))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(turn_rail::MORE_DOT_GAP))
                    .child(dot())
                    .child(dot())
                    .child(dot()),
            );
        }
    }

    if let (Some(slot_ix), Some(entry)) = (explored_slot, explored_entry)
        && let Some(slot) = slots.get(slot_ix)
    {
        let card_top = card_top_for_center(slot.center_y, geom.card_height, vh);
        let bridge_width = (geom.card_x - (geom.rail_x + turn_rail::HIT_WIDTH)).max(0.0);
        let heading = format_slot_heading(slot, &entry.title);
        let body_text = if entry.preview.is_empty() {
            if entry.streaming {
                "답변 작성 중…".to_string()
            } else {
                "표시할 답변 없음".to_string()
            }
        } else {
            entry.preview.clone()
        };
        let is_bookmarked = entry.bookmarked;
        let rail_for_bridge_hover = rail.clone();
        let rail_for_card_hover = rail.clone();
        let rail_for_bookmark = rail.clone();
        let rail_for_card_key = rail.clone();
        let entry_for_bookmark = entry.clone();
        let entry_id_for_bookmark = entry.id.clone();

        let bookmark_btn = render_icon_button_sm(
            "turn-jump-rail-bookmark-btn",
            if is_bookmarked {
                IconName::BookmarkFilled
            } else {
                IconName::Bookmark
            },
            if is_bookmarked {
                "책갈피 해제"
            } else {
                "이 기기에 저장"
            },
            palette,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let toggle_cb = rail_for_bookmark.read(cx).on_toggle_bookmark.clone();
            if let Some(cb) = toggle_cb {
                match cb(entry_for_bookmark.clone(), cx) {
                    Ok(BookmarkToggleOutcome::Saved { .. }) => {
                        rail_for_bookmark.update(cx, |this, cx| {
                            this.mark_bookmark_state(&entry_id_for_bookmark, true, cx);
                            this.status_feedback = Some("책갈피를 저장했어요");
                            cx.notify();
                        });
                    }
                    Ok(BookmarkToggleOutcome::Removed) => {
                        rail_for_bookmark.update(cx, |this, cx| {
                            this.mark_bookmark_state(&entry_id_for_bookmark, false, cx);
                            this.status_feedback = Some("책갈피를 해제했어요");
                            cx.notify();
                        });
                    }
                    Ok(BookmarkToggleOutcome::Locked) => {
                        rail_for_bookmark.update(cx, |this, cx| {
                            this.status_feedback = Some("연결을 확인한 뒤 저장할 수 있어요");
                            cx.notify();
                        });
                    }
                    Err(_) => {
                        rail_for_bookmark.update(cx, |this, cx| {
                            this.status_feedback = Some("저장하지 못했어요. 다시 시도해 주세요");
                            cx.notify();
                        });
                    }
                }
            }
        });

        let preview_card = popover_surface_flat(palette)
            .id("turn-jump-rail-preview-card")
            .w(px(geom.card_width))
            .h(px(geom.card_height))
            .p(px(turn_rail::CARD_PADDING))
            .flex()
            .flex_col()
            .gap(px(turn_rail::CARD_BODY_GAP))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    rail_for_card_key.update(cx, |this, cx| this.close_immediately(cx));
                    cx.stop_propagation();
                } else {
                    rail_for_card_key
                        .update(cx, |this, cx| this.handle_key_down(event, window, cx));
                }
            })
            .child(
                div()
                    .w_full()
                    .h(px(turn_rail::CARD_HEADER_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(turn_rail::CARD_HEADER_GAP))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(turn_rail::CARD_TITLE_SIZE))
                            .line_height(px(turn_rail::CARD_TITLE_LINE_HEIGHT))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(palette.text_primary))
                            .child(heading),
                    )
                    .child(bookmark_btn),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .text_size(px(turn_rail::CARD_BODY_SIZE))
                    .line_height(px(turn_rail::CARD_BODY_LINE_HEIGHT))
                    .text_color(rgb(palette.text_tertiary))
                    .child(status_feedback.map(str::to_string).unwrap_or(body_text)),
            );

        let overlay = div()
            .id("turn-jump-rail-overlay")
            .flex()
            .items_start()
            .child(
                div()
                    .id("turn-jump-rail-bridge")
                    .w(px(bridge_width))
                    .h(px(geom.card_height))
                    .on_hover(move |hovered, _window, cx| {
                        let hovered = *hovered;
                        rail_for_bridge_hover.update(cx, |this, cx| {
                            this.pointer_in_bridge = hovered;
                            if hovered {
                                this.cancel_leave_timer();
                            } else {
                                this.schedule_leave_close(cx);
                            }
                        });
                    }),
            )
            .child(
                div()
                    .id("turn-jump-rail-card-hover-wrap")
                    .on_hover(move |hovered, _window, cx| {
                        let hovered = *hovered;
                        rail_for_card_hover.update(cx, |this, cx| {
                            this.pointer_in_card = hovered;
                            if hovered {
                                this.cancel_leave_timer();
                            } else {
                                this.schedule_leave_close(cx);
                            }
                        });
                    })
                    .child(preview_card),
            );

        let anchor_pos = point(
            px(origin_x + geom.rail_x + turn_rail::HIT_WIDTH),
            px(origin_y + card_top),
        );
        wrapper = wrapper.child(
            deferred(anchored().position(anchor_pos).child(overlay))
                .with_priority(turn_rail::PREVIEW_PRIORITY),
        );
    }

    Some(wrapper.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries(count: usize) -> Vec<TurnRailEntry> {
        (0..count)
            .map(|i| TurnRailEntry {
                id: format!("t-{i}"),
                scope: BookmarkScope::Session {
                    session_id: "s1".to_string(),
                    thread_id: "th1".to_string(),
                },
                target: BookmarkTarget::Turn {
                    turn_id: format!("t-{i}"),
                },
                anchor_item_id: format!("m-{i}"),
                visible_index: i * 2,
                title: format!("질문 {i}"),
                preview: format!("답변 {i}"),
                streaming: i + 1 == count,
                bookmarked: i == 2,
            })
            .collect()
    }

    #[test]
    fn option_1_layout_thresholds_match_spec() {
        assert_eq!(
            resolve_layout_mode(791.0, 600.0, 0.0, 55.5, 10, false, false),
            RailLayoutMode::Hidden
        );
        assert_eq!(
            compute_rail_layout(1440.0, 121.0, 0.0, 380.0, 10, false, false),
            None
        );
        assert_eq!(
            compute_rail_layout(1440.0, 600.0, 0.0, 380.0, 1, false, false),
            None
        );

        let overlay = compute_rail_layout(792.0, 122.0, 0.0, 56.0, 10, false, false).unwrap();
        assert_eq!(overlay.mode, RailLayoutMode::TickRailWithFloatingOverlay);
        assert_eq!(overlay.rail_x, 8.0);
        assert_eq!(overlay.card_x, 56.0);
        assert_eq!(overlay.preview_lines, 2);
        assert_eq!(overlay.card_height, 98.0);

        let overlay_mid = compute_rail_layout(1223.0, 142.0, 0.0, 271.5, 10, false, false).unwrap();
        assert_eq!(
            overlay_mid.mode,
            RailLayoutMode::TickRailWithFloatingOverlay
        );
        assert_eq!(overlay_mid.preview_lines, 3);
        assert_eq!(overlay_mid.card_height, 118.0);

        let sbs_min = compute_rail_layout(1224.0, 600.0, 0.0, 272.0, 20, false, false).unwrap();
        assert_eq!(sbs_min.mode, RailLayoutMode::SideBySide);
        assert_eq!(sbs_min.card_width, 208.0);
        assert_eq!(sbs_min.rail_x, 8.0);
        assert_eq!(sbs_min.card_x + sbs_min.card_width, 264.0);

        let sbs_max = compute_rail_layout(1384.0, 600.0, 0.0, 352.0, 20, false, false).unwrap();
        assert_eq!(sbs_max.mode, RailLayoutMode::SideBySide);
        assert_eq!(sbs_max.card_width, 288.0);
    }

    #[test]
    fn bucketing_covers_all_turns_without_gaps_or_overlaps() {
        let range = RailRange { start: 0, end: 500 };
        let mut cursor = 0usize;
        for slot in 0..120 {
            let b = bucket_range_for_slot(range, slot, 120);
            assert_eq!(b.start, cursor);
            assert!(b.end > b.start);
            for j in b.start..b.end {
                assert_eq!(slot_index_for_turn(range, j, 120), Some(slot));
            }
            cursor = b.end;
        }
        assert_eq!(cursor, 500);
    }

    #[test]
    fn fisheye_wave_and_hover_bridge_triangle_math() {
        assert_eq!(fisheye_wave_length(0), 24.0);
        assert_eq!(fisheye_wave_length(1), 20.0);
        assert_eq!(fisheye_wave_length(2), 16.0);
        assert_eq!(fisheye_wave_length(3), 14.0);
        assert_eq!(fisheye_wave_length(4), 10.0);
        assert_eq!(fisheye_wave_length(5), 8.0);
        assert_eq!(fisheye_wave_length(99), 8.0);

        assert!((fisheye_wave_opacity(24.0) - 1.0).abs() < 1e-4);
        assert!((fisheye_wave_opacity(8.0) - 0.68).abs() < 1e-4);

        assert!(point_in_hover_bridge_triangle(
            (40.0, 200.0),
            (20.0, 200.0),
            56.0,
            150.0,
            250.0
        ));
        assert!(!point_in_hover_bridge_triangle(
            (10.0, 200.0),
            (20.0, 200.0),
            56.0,
            150.0,
            250.0
        ));
        assert!(!point_in_hover_bridge_triangle(
            (40.0, 100.0),
            (20.0, 200.0),
            56.0,
            150.0,
            250.0
        ));
    }

    #[test]
    fn representative_selection_prefers_active_then_bookmark_then_lower_middle() {
        let entries = sample_entries(500);
        let geom = compute_rail_layout(1440.0, 600.0, 0.0, 380.0, 500, true, false).unwrap();
        assert_eq!(geom.slot_count, 120);
        let slots = build_slots(
            &entries,
            RailRange { start: 0, end: 500 },
            &geom,
            Some("t-1"),
            Some(0),
        );
        assert_eq!(slots[0].representative_id, "t-1");
        assert!(slots[0].is_active);
        assert!(slots[0].is_explored);
        assert!(slots[0].has_bookmark);
        assert_eq!(slots[0].wave_length, 24.0);
        assert_eq!(slots[119].has_streaming, true);
    }

    #[test]
    fn sanitize_rail_text_truncates_on_unicode_boundaries() {
        let cleaned = sanitize_rail_text("  첫 줄\n\n둘째   줄  ", 120);
        assert_eq!(cleaned, "첫 줄 둘째 줄");
        let truncated = sanitize_rail_text("가나다라마바사아자차", 4);
        assert_eq!(truncated, "가나다라…");
    }
}
