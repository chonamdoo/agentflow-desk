use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Task, Window, WindowId, anchored,
    canvas, deferred, div, fill, point, px, rgb, rgba, size,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, popover_surface_flat, radius, space, turn_rail, type_scale,
};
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
    pub speaker_label: Option<String>,
    pub streaming: bool,
    pub bookmarked: bool,
}

pub fn format_speaker_badge(speakers: &[String]) -> Option<String> {
    let mut unique: Vec<&str> = Vec::new();
    for raw in speakers {
        let trimmed = raw.trim();
        if trimmed.is_empty() || unique.contains(&trimmed) {
            continue;
        }
        unique.push(trimmed);
    }
    match unique.len() {
        0 => None,
        1 => Some(unique[0].to_string()),
        2 => Some(format!("{} · {}", unique[0], unique[1])),
        n => Some(format!("{} · {} +{}", unique[0], unique[1], n - 2)),
    }
}

pub fn is_turn_jump_shortcut(modifiers: &gpui::Modifiers, key: &str) -> Option<isize> {
    let mac_combo = modifiers.platform && modifiers.alt && !modifiers.control && !modifiers.shift;
    let ctrl_combo = modifiers.control && modifiers.alt && !modifiers.platform && !modifiers.shift;
    if !mac_combo && !ctrl_combo {
        return None;
    }
    match key {
        "up" => Some(-1),
        "down" => Some(1),
        _ => None,
    }
}

pub fn filtered_turn_entries(
    entries: &[TurnRailEntry],
    bookmarked_only: bool,
) -> Vec<(usize, &TurnRailEntry)> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !bookmarked_only || entry.bookmarked)
        .collect()
}

pub fn adjacent_turn_index(
    entries: &[TurnRailEntry],
    current_idx: usize,
    delta: isize,
    bookmarked_only: bool,
) -> Option<usize> {
    if entries.is_empty() {
        return None;
    }
    let clamped_current = current_idx.min(entries.len() - 1);
    if !bookmarked_only {
        return Some(if delta < 0 {
            clamped_current.saturating_sub(delta.unsigned_abs())
        } else if delta > 0 {
            clamped_current
                .saturating_add(delta as usize)
                .min(entries.len() - 1)
        } else {
            clamped_current
        });
    }
    let bookmarked_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(ix, entry)| entry.bookmarked.then_some(ix))
        .collect();
    if bookmarked_indices.is_empty() {
        return None;
    }
    if delta < 0 {
        bookmarked_indices
            .iter()
            .rev()
            .copied()
            .find(|&ix| ix < clamped_current)
    } else if delta > 0 {
        bookmarked_indices
            .iter()
            .copied()
            .find(|&ix| ix > clamped_current)
    } else if entries[clamped_current].bookmarked {
        Some(clamped_current)
    } else {
        bookmarked_indices.first().copied()
    }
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct SlotCacheKey {
    entries_rev: u64,
    range: RailRange,
    slot_count: usize,
    slot_top_bits: u32,
    slot_span_bits: u32,
    active_id: Option<String>,
    explored_slot: Option<usize>,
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

pub fn conservative_reading_left(viewport_width: f32, measured_column_left: Option<f32>) -> f32 {
    let centered = ((viewport_width - turn_rail::READING_COLUMN_WIDTH) * 0.5).max(0.0);
    match measured_column_left {
        Some(measured) if measured.is_finite() && measured >= 0.0 => centered.min(measured),
        _ => centered,
    }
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

pub fn should_hold_hover_bridge(
    point_now: (f32, f32),
    prev: Option<(f32, f32)>,
    origin: (f32, f32),
    card_left_x: f32,
    card_top_y: f32,
    card_bottom_y: f32,
) -> bool {
    let moving_right = prev.is_some_and(|p| point_now.0 > p.0);
    moving_right
        && point_in_hover_bridge_triangle(point_now, origin, card_left_x, card_top_y, card_bottom_y)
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

pub fn format_slot_heading(slot: &SlotView, display_index: usize, entry_title: &str) -> String {
    if slot.is_bucket() {
        format!(
            "{}–{} · {}  {}",
            slot.start + 1,
            slot.end,
            display_index + 1,
            entry_title
        )
    } else {
        entry_title.to_string()
    }
}

pub fn resolve_explored_entry_index(
    entries: &[TurnRailEntry],
    explored_id: Option<&str>,
    slot: &SlotView,
) -> Option<usize> {
    if let Some(id) = explored_id
        && let Some(idx) = entries.iter().position(|e| e.id == id)
        && idx >= slot.start
        && idx < slot.end
    {
        return Some(idx);
    }
    (slot.representative_idx < entries.len()).then_some(slot.representative_idx)
}

fn resolve_explored_slot_for_id(
    entries: &[TurnRailEntry],
    range: RailRange,
    explored_id: &str,
    slot_count: usize,
) -> Option<usize> {
    entries
        .iter()
        .position(|e| e.id == explored_id)
        .filter(|&idx| idx >= range.start && idx < range.end)
        .and_then(|idx| slot_index_for_turn(range, idx, slot_count))
}

pub type JumpHandler = Arc<dyn Fn(TurnRailEntry, &mut Window, &mut gpui::App) + 'static>;
pub type ReturnHandler = Arc<dyn Fn(&mut Window, &mut gpui::App) + 'static>;
pub type ToggleBookmarkHandler =
    Arc<dyn Fn(TurnRailEntry, &mut gpui::App) -> Result<BookmarkToggleOutcome, String> + 'static>;

fn reset_list_on_close(list_open: &mut bool) -> bool {
    std::mem::take(list_open)
}

fn should_close_list_for_entries(entry_count: usize) -> bool {
    entry_count <= 1
}

pub fn compute_list_popover_max_height(remaining_list_height: f32) -> f32 {
    if !remaining_list_height.is_finite() || remaining_list_height <= 0.0 {
        return 0.0;
    }
    (remaining_list_height - space::S3U).max(0.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct RailReturnState {
    pub scope_key: String,
    pub following_latest: bool,
    pub anchor_item_id: Option<String>,
    pub offset_in_item_px: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RailReturnTarget {
    Bottom,
    Item {
        row_ix: usize,
        offset_in_item_px: f32,
    },
}

pub fn record_return_state(
    slot: &mut Option<RailReturnState>,
    scope_key: String,
    following_latest: bool,
    anchor_item_id: Option<String>,
    offset_in_item_px: f32,
) {
    if slot
        .as_ref()
        .is_some_and(|saved| saved.scope_key == scope_key)
    {
        return;
    }
    *slot = Some(RailReturnState {
        scope_key,
        following_latest,
        anchor_item_id,
        offset_in_item_px,
    });
}

pub fn clear_return_state_if_scope_mismatch(
    slot: &mut Option<RailReturnState>,
    active_scope_key: Option<&str>,
) {
    let matches = match (slot.as_ref(), active_scope_key) {
        (Some(saved), Some(scope)) => saved.scope_key == scope,
        _ => false,
    };
    if !matches {
        *slot = None;
    }
}

pub fn resolve_return_target<F>(
    slot: &mut Option<RailReturnState>,
    active_scope_key: &str,
    find_row_ix: F,
) -> Option<RailReturnTarget>
where
    F: FnOnce(&str) -> Option<usize>,
{
    let matches = slot
        .as_ref()
        .is_some_and(|saved| saved.scope_key == active_scope_key);
    if !matches {
        *slot = None;
        return None;
    }
    let saved = slot.take()?;
    if saved.following_latest {
        return Some(RailReturnTarget::Bottom);
    }
    let anchor_id = saved.anchor_item_id?;
    let row_ix = find_row_ix(&anchor_id)?;
    Some(RailReturnTarget::Item {
        row_ix,
        offset_in_item_px: saved.offset_in_item_px,
    })
}

fn perform_bookmark_toggle(rail: &Entity<TurnJumpRail>, entry: TurnRailEntry, cx: &mut gpui::App) {
    let toggle_cb = rail.read(cx).on_toggle_bookmark.clone();
    let entry_id = entry.id.clone();
    if let Some(cb) = toggle_cb {
        match cb(entry, cx) {
            Ok(BookmarkToggleOutcome::Saved { .. }) => {
                rail.update(cx, |this, cx| {
                    this.mark_bookmark_state(&entry_id, true, cx);
                    this.status_feedback = Some(("책갈피를 저장했어요", false));
                    cx.notify();
                });
            }
            Ok(BookmarkToggleOutcome::Removed) => {
                rail.update(cx, |this, cx| {
                    this.mark_bookmark_state(&entry_id, false, cx);
                    this.status_feedback = Some(("책갈피를 해제했어요", false));
                    cx.notify();
                });
            }
            Ok(BookmarkToggleOutcome::Locked) => {
                rail.update(cx, |this, cx| {
                    this.status_feedback = Some(("연결을 확인한 뒤 저장할 수 있어요", true));
                    cx.notify();
                });
            }
            Err(_) => {
                rail.update(cx, |this, cx| {
                    this.status_feedback = Some(("저장하지 못했어요. 다시 시도해 주세요", true));
                    cx.notify();
                });
            }
        }
    }
}

pub struct TurnJumpRail {
    focus_handle: FocusHandle,
    card_focus_handle: FocusHandle,
    bookmark_focus_handle: FocusHandle,
    focus_bound_window: Option<WindowId>,
    conversation_scope_key: Option<String>,
    entries: Vec<TurnRailEntry>,
    entries_rev: u64,
    has_more_before: bool,
    bookmarked_only: bool,
    list_open: bool,
    has_return_position: bool,
    list_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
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
    measured_column_left: Option<f32>,
    last_geometry: Option<RailGeometry>,
    slot_cache: Option<(SlotCacheKey, Vec<SlotView>)>,
    status_feedback: Option<(&'static str, bool)>,
    on_jump: Option<JumpHandler>,
    on_return: Option<ReturnHandler>,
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
            focus_handle: cx.focus_handle().tab_stop(true),
            card_focus_handle: cx.focus_handle().tab_stop(true),
            bookmark_focus_handle: cx.focus_handle().tab_stop(true),
            focus_bound_window: None,
            conversation_scope_key: None,
            entries: Vec::new(),
            entries_rev: 0,
            has_more_before: false,
            bookmarked_only: false,
            list_open: false,
            has_return_position: false,
            list_trigger_bounds: Rc::new(Cell::new(None)),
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
            measured_column_left: None,
            last_geometry: None,
            slot_cache: None,
            status_feedback: None,
            on_jump: None,
            on_return: None,
            on_toggle_bookmark: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.list_open || self.explored_slot.is_some() || !self.range_stack.is_empty()
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn bookmarked_only(&self) -> bool {
        self.bookmarked_only
    }

    pub fn toggle_bookmarked_only(&mut self, cx: &mut Context<Self>) {
        self.bookmarked_only = !self.bookmarked_only;
        cx.notify();
    }

    pub fn toggle_list_open(&mut self, cx: &mut Context<Self>) {
        if self.entries.len() <= 1 {
            self.list_open = false;
            return;
        }
        self.list_open = !self.list_open;
        if self.list_open {
            self.cancel_leave_timer();
            self.reset_exploration_fields();
        }
        cx.notify();
    }

    pub fn close_list(&mut self, cx: &mut Context<Self>) {
        if self.list_open {
            self.list_open = false;
            cx.notify();
        }
    }

    pub fn step_turn(
        &mut self,
        delta: isize,
        bookmarked_only: bool,
        cx: &mut Context<Self>,
    ) -> Option<TurnRailEntry> {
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
        let target_idx = adjacent_turn_index(&self.entries, current_idx, delta, bookmarked_only)?;
        let entry = self.entries.get(target_idx).cloned()?;
        let active_changed = self.active_id.as_deref() != Some(entry.id.as_str());
        self.active_id = Some(entry.id.clone());
        self.range_stack.clear();
        self.last_geometry = None;
        self.slot_cache = None;
        self.close_immediately(cx);
        if active_changed {
            cx.notify();
        }
        Some(entry)
    }

    pub fn set_handlers(
        &mut self,
        on_jump: JumpHandler,
        on_toggle_bookmark: ToggleBookmarkHandler,
    ) {
        self.on_jump = Some(on_jump);
        self.on_toggle_bookmark = Some(on_toggle_bookmark);
    }

    pub fn set_return_handler(&mut self, on_return: ReturnHandler) {
        self.on_return = Some(on_return);
    }

    pub fn set_return_position_available(&mut self, available: bool) {
        self.has_return_position = available;
    }

    pub fn set_layout_inputs(
        &mut self,
        viewport_bounds: Bounds<Pixels>,
        measured_column_left: Option<f32>,
    ) {
        self.viewport_bounds = Some(viewport_bounds);
        self.measured_column_left = measured_column_left;
    }

    fn ensure_focus_subscriptions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let win_id = window.window_handle().window_id();
        if self.focus_bound_window == Some(win_id) {
            return;
        }
        self.focus_bound_window = Some(win_id);
        for handle in [
            self.focus_handle.clone(),
            self.card_focus_handle.clone(),
            self.bookmark_focus_handle.clone(),
        ] {
            let is_card_child =
                handle == self.card_focus_handle || handle == self.bookmark_focus_handle;
            cx.on_focus(&handle, window, move |this, _, _| {
                if is_card_child {
                    this.card_focused = true;
                }
                this.cancel_leave_timer();
            })
            .detach();
            cx.on_blur(&handle, window, move |this, window, cx| {
                let any_focused = this.focus_handle.is_focused(window)
                    || this.card_focus_handle.is_focused(window)
                    || this.bookmark_focus_handle.is_focused(window);
                let card_focused = this.card_focus_handle.is_focused(window)
                    || this.bookmark_focus_handle.is_focused(window);
                this.card_focused = card_focused;
                if !any_focused {
                    this.keyboard_exploring = false;
                    this.schedule_leave_close(cx);
                }
            })
            .detach();
        }
    }

    fn reset_exploration_fields(&mut self) {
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
        self.slot_cache = None;
    }

    fn shift_range_stack_for_prepend(&mut self, prev_first_id: Option<&str>) {
        let Some(first_id) = prev_first_id else {
            return;
        };
        if let Some(delta) = self.entries.iter().position(|e| e.id == first_id)
            && delta > 0
        {
            for range in &mut self.range_stack {
                range.start = range.start.saturating_add(delta);
                range.end = range.end.saturating_add(delta);
            }
        }
    }

    pub fn sync_data_quiet(
        &mut self,
        scope_key: Option<&str>,
        entries: Vec<TurnRailEntry>,
        has_more_before: bool,
        active_id: Option<String>,
    ) -> bool {
        let next_scope = scope_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let scope_changed = self.conversation_scope_key != next_scope;
        let entries_changed = self.entries != entries;
        let data_changed = scope_changed
            || entries_changed
            || self.has_more_before != has_more_before
            || self.active_id != active_id;
        if !data_changed {
            return false;
        }
        let prev_first_id = self.entries.first().map(|e| e.id.clone());
        let prev_explored_id = self.explored_id.clone();
        self.conversation_scope_key = next_scope;
        self.entries = entries;
        if entries_changed {
            self.entries_rev = self.entries_rev.wrapping_add(1);
            self.slot_cache = None;
        }
        self.has_more_before = has_more_before;
        self.active_id = active_id;

        if scope_changed {
            self.range_stack.clear();
            self.bookmarked_only = false;
            self.list_open = false;
            self.has_return_position = false;
            self.last_geometry = None;
            self.reset_exploration_fields();
            return true;
        }

        if entries_changed && !self.range_stack.is_empty() {
            self.shift_range_stack_for_prepend(prev_first_id.as_deref());
            self.range_stack
                .retain(|r| r.end <= self.entries.len() && r.start < r.end);
        }
        if should_close_list_for_entries(self.entries.len()) {
            self.range_stack.clear();
            reset_list_on_close(&mut self.list_open);
        }
        let should_close = prev_explored_id
            .is_some_and(|id| !self.entries.iter().any(|e| e.id == id))
            || should_close_list_for_entries(self.entries.len());
        if should_close {
            self.reset_exploration_fields();
        } else if let Some(explored_id) = self.explored_id.clone()
            && let Some(idx) = self.entries.iter().position(|e| e.id == explored_id)
        {
            let range = self.current_range();
            if idx >= range.start && idx < range.end {
                if let Some(geom) = self.recompute_current_geometry() {
                    self.last_geometry = Some(geom);
                    self.explored_slot = slot_index_for_turn(range, idx, geom.slot_count);
                }
            } else {
                self.reset_exploration_fields();
            }
        }
        true
    }

    pub fn sync_data(
        &mut self,
        scope_key: Option<&str>,
        entries: Vec<TurnRailEntry>,
        has_more_before: bool,
        active_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sync_data_quiet(scope_key, entries, has_more_before, active_id) {
            cx.notify();
        }
    }

    pub fn clear_state(&mut self, cx: &mut Context<Self>) {
        self.conversation_scope_key = None;
        self.entries.clear();
        self.entries_rev = self.entries_rev.wrapping_add(1);
        self.has_more_before = false;
        self.bookmarked_only = false;
        self.list_open = false;
        self.has_return_position = false;
        self.active_id = None;
        self.range_stack.clear();
        self.last_geometry = None;
        self.slot_cache = None;
        self.close_immediately(cx);
    }

    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.list_open {
            self.list_open = false;
            cx.notify();
            return true;
        }
        if self.range_stack.pop().is_some() {
            self.explored_slot = None;
            self.explored_id = None;
            self.keyboard_exploring = false;
            self.bridge_origin = None;
            self.slot_cache = None;
            self.last_geometry = self.recompute_current_geometry();
            cx.notify();
            return true;
        }
        if self.explored_slot.is_some()
            || self.explored_id.is_some()
            || self.status_feedback.is_some()
        {
            self.close_immediately(cx);
            return true;
        }
        false
    }

    pub fn close_quiet(&mut self) -> bool {
        let had = reset_list_on_close(&mut self.list_open)
            || self.explored_slot.is_some()
            || self.explored_id.is_some()
            || self.pointer_in_rail
            || self.pointer_in_bridge
            || self.pointer_in_card
            || self.card_focused
            || self.keyboard_exploring
            || self.status_feedback.is_some();
        self.reset_exploration_fields();
        had
    }

    pub fn close_immediately(&mut self, cx: &mut Context<Self>) {
        if self.close_quiet() {
            cx.notify();
        }
    }

    pub fn mark_bookmark_state(
        &mut self,
        entry_id: &str,
        bookmarked: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == entry_id)
            && entry.bookmarked != bookmarked
        {
            entry.bookmarked = bookmarked;
            self.entries_rev = self.entries_rev.wrapping_add(1);
            self.slot_cache = None;
            cx.notify();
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
        let reading_left = conservative_reading_left(vw, self.measured_column_left);
        let range = self.current_range();
        let is_expanded = !self.range_stack.is_empty();
        if resolve_layout_mode(
            vw,
            vh,
            0.0,
            reading_left,
            range.len(),
            self.has_more_before,
            is_expanded,
        ) == RailLayoutMode::Hidden
        {
            return None;
        }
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

    fn recompute_current_geometry(&self) -> Option<RailGeometry> {
        self.viewport_bounds
            .and_then(|vp| self.compute_geometry(vp))
    }

    fn sync_explored_slot_for_geometry(&mut self, geom: &RailGeometry) {
        let Some(explored_id) = self.explored_id.as_deref() else {
            return;
        };
        let range = self.current_range();
        let next_slot =
            resolve_explored_slot_for_id(&self.entries, range, explored_id, geom.slot_count);
        if self.explored_slot != next_slot {
            self.explored_slot = next_slot;
            self.slot_cache = None;
        }
        if next_slot.is_none() {
            self.explored_id = None;
            self.bridge_origin = None;
        }
    }

    fn current_slots_cached(&mut self, geom: &RailGeometry) -> Vec<SlotView> {
        let range = self.current_range();
        let key = SlotCacheKey {
            entries_rev: self.entries_rev,
            range,
            slot_count: geom.slot_count,
            slot_top_bits: geom.slot_top.to_bits(),
            slot_span_bits: geom.slot_span.to_bits(),
            active_id: self.active_id.clone(),
            explored_slot: self.explored_slot,
        };
        if let Some((cached_key, cached_slots)) = &self.slot_cache
            && *cached_key == key
        {
            return cached_slots.clone();
        }
        let slots = build_slots(
            &self.entries,
            range,
            geom,
            self.active_id.as_deref(),
            self.explored_slot,
        );
        self.slot_cache = Some((key, slots.clone()));
        slots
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

        let prev_pos = self.last_pointer_local;
        if let (Some(explored_slot), Some(origin)) = (self.explored_slot, self.bridge_origin) {
            let slots = self.current_slots_cached(geom);
            if let Some(slot) = slots.get(explored_slot) {
                let vh = self
                    .viewport_bounds
                    .map(|b| f32::from(b.size.height))
                    .unwrap_or(turn_rail::MIN_VIEWPORT_HEIGHT);
                let card_top = card_top_for_center(slot.center_y, geom.card_height, vh);
                if should_hold_hover_bridge(
                    local_pos,
                    prev_pos,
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
        self.explored_slot = Some(slot_ix);
        let slots = self.current_slots_cached(geom);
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
        let slots = self.current_slots_cached(geom);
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
            self.slot_cache = None;
            self.last_geometry = self.recompute_current_geometry();
            self.await_pointer_move_after_expand = true;
            cx.notify();
            return;
        }
        if let Some(entry) = self.entries.get(slot.representative_idx).cloned() {
            self.range_stack.clear();
            self.last_geometry = None;
            self.slot_cache = None;
            self.close_immediately(cx);
            if let Some(on_jump) = self.on_jump.clone() {
                on_jump(entry, window, cx);
            }
        }
    }

    fn jump_to_explored_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.get(idx).cloned() {
            self.list_open = false;
            self.range_stack.clear();
            self.last_geometry = None;
            self.slot_cache = None;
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
        if let Some(delta) = is_turn_jump_shortcut(&event.keystroke.modifiers, key) {
            if let Some(entry) = self.step_turn(delta, self.bookmarked_only, cx) {
                if let Some(on_jump) = self.on_jump.clone() {
                    on_jump(entry, window, cx);
                }
                cx.stop_propagation();
            }
            return;
        }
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
            "up" => adjacent_turn_index(&self.entries, current_idx, -1, self.bookmarked_only),
            "down" => adjacent_turn_index(&self.entries, current_idx, 1, self.bookmarked_only),
            "home" => {
                if self.bookmarked_only {
                    self.entries.iter().position(|e| e.bookmarked)
                } else {
                    Some(0)
                }
            }
            "end" => {
                if self.bookmarked_only {
                    self.entries.iter().rposition(|e| e.bookmarked)
                } else {
                    Some(self.entries.len() - 1)
                }
            }
            "enter" | "space" => {
                self.jump_to_explored_index(current_idx, window, cx);
                cx.stop_propagation();
                return;
            }
            "escape" => {
                if self.handle_escape(cx) {
                    cx.stop_propagation();
                }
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
                self.slot_cache = None;
                self.last_geometry = self.recompute_current_geometry();
            }
            let active_range = self.current_range();
            if let Some(geom) = self.recompute_current_geometry().or(self.last_geometry) {
                self.last_geometry = Some(geom);
                self.explored_slot = slot_index_for_turn(active_range, idx, geom.slot_count);
            }
            self.explored_id = self.entries.get(idx).map(|e| e.id.clone());
            self.slot_cache = None;
            self.status_feedback = None;
            cx.stop_propagation();
            cx.notify();
        }
    }
}

pub fn render_turn_jump_rail_header_bar(
    rail: &Entity<TurnJumpRail>,
    theme_mode: ThemeMode,
    list_viewport_bounds: Bounds<Pixels>,
    cx: &mut gpui::App,
) -> Option<AnyElement> {
    let palette = ThemePalette::for_mode(theme_mode);
    let (
        active_idx,
        total_entries,
        bookmark_count,
        bookmarked_only,
        list_open,
        has_return_position,
        active_id,
        status_feedback,
        list_items,
        trigger_bounds_cell,
    ) = rail.update(cx, |this, _| {
        if this.entries.len() <= 1 {
            this.list_open = false;
            return None;
        }
        let active_idx = this
            .active_id
            .as_deref()
            .and_then(|id| this.entries.iter().position(|e| e.id == id))
            .unwrap_or_else(|| this.entries.len().saturating_sub(1));
        let total_entries = this.entries.len();
        let bookmark_count = this.entries.iter().filter(|e| e.bookmarked).count();
        let list_items: Vec<(usize, TurnRailEntry)> = if this.list_open {
            filtered_turn_entries(&this.entries, this.bookmarked_only)
                .into_iter()
                .map(|(ix, item)| (ix, item.clone()))
                .collect()
        } else {
            Vec::new()
        };
        Some((
            active_idx,
            total_entries,
            bookmark_count,
            this.bookmarked_only,
            this.list_open,
            this.has_return_position,
            this.active_id.clone(),
            this.status_feedback,
            list_items,
            this.list_trigger_bounds.clone(),
        ))
    })?;

    let vw: f32 = list_viewport_bounds.size.width.into();
    let vh: f32 = list_viewport_bounds.size.height.into();
    let origin_x: f32 = list_viewport_bounds.origin.x.into();
    let origin_y: f32 = list_viewport_bounds.origin.y.into();

    let rail_for_trigger = rail.clone();
    let trigger_icon = if bookmarked_only || bookmark_count > 0 {
        IconName::BookmarkFilled
    } else {
        IconName::Bookmark
    };
    let trigger_label = if bookmark_count > 0 {
        format!(
            "바로가기 {} / {} · {}",
            active_idx + 1,
            total_entries,
            bookmark_count
        )
    } else {
        format!("바로가기 {} / {}", active_idx + 1, total_entries)
    };
    let trigger_bounds_probe = trigger_bounds_cell.clone();
    let trigger_btn = div()
        .id("turn-jump-rail-list-trigger")
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .border_1()
        .border_color(if list_open || bookmarked_only {
            rgb(palette.line2)
        } else {
            rgb(palette.border_subtle)
        })
        .bg(rgb(palette.surface_card))
        .when(list_open || bookmarked_only, |el| el.bg(rgba(palette.sel)))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(palette.hov)))
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .child(icon_svg(
            trigger_icon,
            space::S3U,
            rgb(if bookmarked_only || bookmark_count > 0 {
                palette.text_primary
            } else {
                palette.text_secondary
            })
            .into(),
        ))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(palette.text_primary))
                .whitespace_nowrap()
                .child(trigger_label),
        )
        .child(icon_svg(
            IconName::ChevronDown,
            space::S3U,
            rgb(palette.text_tertiary).into(),
        ))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            rail_for_trigger.update(cx, |this, cx| {
                this.toggle_list_open(cx);
            });
        });

    let rail_for_return = rail.clone();
    let back_btn = has_return_position.then(|| {
        div()
            .id("turn-jump-rail-back-btn")
            .flex_shrink_0()
            .px(px(space::S2U))
            .py(px(space::S1U))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(rgb(palette.border_subtle))
            .bg(rgb(palette.surface_card))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette.hov)))
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .child(icon_svg(
                IconName::ArrowLeft,
                space::S3U,
                rgb(palette.text_secondary).into(),
            ))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(palette.text_primary))
                    .whitespace_nowrap()
                    .child("원래 위치"),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let on_return = rail_for_return.update(cx, |this, cx| {
                    this.has_return_position = false;
                    cx.notify();
                    this.on_return.clone()
                });
                if let Some(cb) = on_return {
                    cb(window, cx);
                }
            })
    });

    let mut header_bar = div()
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .border_b_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .on_children_prepainted(move |children, _, _| {
            trigger_bounds_probe.set(children.first().copied());
        })
        .child(trigger_btn)
        .when_some(back_btn, |row, btn| row.child(btn));

    if list_open && vh > 0.0 {
        let rail_for_filter = rail.clone();
        let rail_for_close = rail.clone();
        let rail_for_outside = rail.clone();
        let trigger_bounds_out = trigger_bounds_cell;
        let popover_width = (turn_rail::CARD_MAX_WIDTH + turn_rail::CARD_MIN_WIDTH)
            .min((vw - space::S6U).max(turn_rail::CARD_MIN_WIDTH));
        let popover_max_h = compute_list_popover_max_height(vh);
        let anchor_x = origin_x + space::S3U;
        let anchor_y = origin_y + space::S1U;
        let filtered_count = list_items.len();

        let filter_btn = div()
            .id("turn-jump-rail-filter-bookmarked")
            .px(px(space::S2U))
            .py(px(space::S1U))
            .rounded(px(radius::SM))
            .border_1()
            .border_color(if bookmarked_only {
                rgb(palette.line2)
            } else {
                rgb(palette.border_subtle)
            })
            .bg(crate::theme::transparent())
            .when(bookmarked_only, |el| el.bg(rgba(palette.sel)))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette.hov)))
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .child(icon_svg(
                if bookmarked_only {
                    IconName::BookmarkFilled
                } else {
                    IconName::Bookmark
                },
                space::S3U,
                rgb(if bookmarked_only {
                    palette.text_primary
                } else {
                    palette.text_secondary
                })
                .into(),
            ))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(if bookmarked_only {
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    }))
                    .whitespace_nowrap()
                    .child("책갈피만"),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                rail_for_filter.update(cx, |this, cx| {
                    this.toggle_bookmarked_only(cx);
                });
            });

        let close_btn = render_icon_button_sm(
            "turn-jump-rail-list-close",
            IconName::Close,
            "대화 턴 목록 닫기",
            palette,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            rail_for_close.update(cx, |this, cx| {
                this.close_list(cx);
            });
        });

        let mut list_body = div()
            .id("turn-jump-rail-list-scroll")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(space::S1U));

        if list_items.is_empty() {
            list_body = list_body.child(
                div()
                    .id("turn-jump-rail-filter-empty")
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S4U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.text_tertiary))
                    .child("책갈피한 턴이 아직 없어요."),
            );
        } else {
            for (orig_idx, item) in list_items {
                let is_current = active_id.as_deref() == Some(item.id.as_str());
                let is_bookmarked = item.bookmarked;
                let rail_for_jump = rail.clone();
                let rail_for_bm = rail.clone();
                let item_for_bm = item.clone();
                let preview_text = if item.preview.is_empty() {
                    if item.streaming {
                        "답변 작성 중…".to_string()
                    } else {
                        "표시할 답변 없음".to_string()
                    }
                } else {
                    item.preview.clone()
                };
                let row = div()
                    .id(("turn-jump-rail-list-row", orig_idx))
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(crate::theme::transparent())
                    .when(is_current, |el| el.bg(rgba(palette.sel)))
                    .flex()
                    .items_start()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .id(("turn-jump-rail-list-jump", orig_idx))
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(palette.hov)))
                            .rounded(px(radius::XS))
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                rail_for_jump.update(cx, |this, cx| {
                                    this.jump_to_explored_index(orig_idx, window, cx);
                                });
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.text_tertiary))
                                            .child(format!("{}", orig_idx + 1)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.text_primary))
                                            .child(item.title),
                                    ),
                            )
                            .when_some(item.speaker_label, |col, label| {
                                col.child(
                                    div()
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.text_secondary))
                                        .truncate()
                                        .child(label),
                                )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child(preview_text),
                            ),
                    )
                    .child(
                        render_icon_button_sm(
                            ("turn-jump-rail-list-bookmark", orig_idx),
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
                            perform_bookmark_toggle(&rail_for_bm, item_for_bm.clone(), cx);
                        }),
                    );
                list_body = list_body.child(row);
            }
        }

        let popover = popover_surface_flat(palette)
            .id("turn-jump-rail-list-popover")
            .occlude()
            .w(px(popover_width))
            .max_h(px(popover_max_h))
            .p(px(space::S2_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down_out(move |event, _, cx| {
                if !trigger_bounds_out
                    .get()
                    .is_some_and(|bounds| bounds.contains(&event.position))
                {
                    rail_for_outside.update(cx, |this, cx| {
                        this.close_list(cx);
                    });
                }
            })
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pb(px(space::S1_5U))
                    .border_b_1()
                    .border_color(rgb(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(palette.text_primary))
                                    .whitespace_nowrap()
                                    .child("바로가기"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_tertiary))
                                    .whitespace_nowrap()
                                    .child(format!("{filtered_count}/{total_entries}")),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(filter_btn)
                            .child(close_btn),
                    ),
            )
            .when_some(status_feedback, |el, (msg, is_error)| {
                el.child(
                    div()
                        .id("turn-jump-rail-status-feedback")
                        .w_full()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(if is_error {
                            palette.failed
                        } else {
                            palette.done
                        }))
                        .child(msg),
                )
            })
            .child(list_body);

        header_bar = header_bar.child(
            deferred(
                anchored()
                    .position(point(px(anchor_x), px(anchor_y)))
                    .child(popover),
            )
            .with_priority(turn_rail::PREVIEW_PRIORITY),
        );
    }

    Some(header_bar.into_any_element())
}

pub fn render_turn_jump_rail(
    rail: &Entity<TurnJumpRail>,
    theme_mode: ThemeMode,
    viewport_bounds: Bounds<Pixels>,
    measured_column_left: Option<f32>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Option<AnyElement> {
    let palette = ThemePalette::for_mode(theme_mode);
    let snapshot = rail.update(cx, |this, cx| {
        this.ensure_focus_subscriptions(window, cx);
        this.set_layout_inputs(viewport_bounds, measured_column_left);
        if this.entries.len() <= 1 {
            this.list_open = false;
            return None;
        }
        let geom = this.compute_geometry(viewport_bounds)?;
        this.last_geometry = Some(geom);
        this.sync_explored_slot_for_geometry(&geom);
        let slots = this.current_slots_cached(&geom);
        let explored = this.explored_slot.and_then(|ix| slots.get(ix).cloned());
        let explored_idx = explored.as_ref().and_then(|slot| {
            resolve_explored_entry_index(&this.entries, this.explored_id.as_deref(), slot)
        });
        let entry = explored_idx.and_then(|idx| this.entries.get(idx).cloned());
        Some((
            geom,
            slots,
            this.explored_slot,
            explored_idx,
            entry,
            !this.range_stack.is_empty(),
            this.has_more_before,
            this.focus_handle.clone(),
            this.card_focus_handle.clone(),
            this.bookmark_focus_handle.clone(),
            this.status_feedback,
        ))
    })?;

    let (
        geom,
        slots,
        explored_slot,
        explored_idx,
        explored_entry,
        is_expanded,
        has_more_before,
        focus_handle,
        card_focus_handle,
        bookmark_focus_handle,
        status_feedback,
    ) = snapshot;

    let vh: f32 = viewport_bounds.size.height.into();
    let origin_x: f32 = viewport_bounds.origin.x.into();
    let origin_y: f32 = viewport_bounds.origin.y.into();

    let mut wrapper = div().id("turn-jump-rail-root").absolute().inset_0();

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
    let rail_hit_bounds = Bounds::new(
        point(px(origin_x + rail_hit_x), px(origin_y + geom.hit_top)),
        size(px(turn_rail::HIT_WIDTH), px(geom.hit_height)),
    );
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
        .tab_stop(true)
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
                    if !this.card_focused {
                        this.keyboard_exploring = false;
                    }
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
                        this.current_slots_cached(&geom_copy)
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

    wrapper = wrapper.child(hit_strip);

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
                            this.bridge_origin = None;
                            this.slot_cache = None;
                            this.last_geometry = this.recompute_current_geometry();
                            cx.notify();
                        });
                    })
                    .child("‹"),
            );
        }
    } else if has_more_before && let Some(more_y) = geom.has_more_y {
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

    if let (Some(slot_ix), Some(entry_idx), Some(entry)) =
        (explored_slot, explored_idx, explored_entry)
        && let Some(slot) = slots.get(slot_ix)
    {
        let card_top = card_top_for_center(slot.center_y, geom.card_height, vh);
        let bridge_width = (geom.card_x - (geom.rail_x + turn_rail::HIT_WIDTH)).max(0.0);
        let heading = format_slot_heading(slot, entry_idx, &entry.title);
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
        let rail_for_bookmark_click = rail.clone();
        let rail_for_bookmark_key = rail.clone();
        let rail_for_card_key = rail.clone();
        let rail_for_outside = rail.clone();
        let entry_for_bookmark_click = entry.clone();
        let entry_for_bookmark_key = entry.clone();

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
        .track_focus(&bookmark_focus_handle)
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_key_down(
            move |event, window, cx| match event.keystroke.key.as_str() {
                "enter" | "space" => {
                    cx.stop_propagation();
                    perform_bookmark_toggle(
                        &rail_for_bookmark_key,
                        entry_for_bookmark_key.clone(),
                        cx,
                    );
                }
                "escape" => {
                    cx.stop_propagation();
                    rail_for_bookmark_key.update(cx, |this, cx| {
                        this.handle_escape(cx);
                    });
                }
                _ => {
                    rail_for_bookmark_key
                        .update(cx, |this, cx| this.handle_key_down(event, window, cx));
                }
            },
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            perform_bookmark_toggle(
                &rail_for_bookmark_click,
                entry_for_bookmark_click.clone(),
                cx,
            );
        });

        let preview_card = popover_surface_flat(palette)
            .id("turn-jump-rail-preview-card")
            .track_focus(&card_focus_handle)
            .tab_index(0)
            .tab_stop(true)
            .w(px(geom.card_width))
            .h(px(geom.card_height))
            .p(px(turn_rail::CARD_PADDING))
            .flex()
            .flex_col()
            .gap(px(turn_rail::CARD_BODY_GAP))
            .overflow_hidden()
            .focus(|s| {
                s.border(px(turn_rail::CARD_FOCUS_BORDER))
                    .border_color(rgb(palette.ring))
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    cx.stop_propagation();
                    rail_for_card_key.update(cx, |this, cx| {
                        this.handle_escape(cx);
                    });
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
                    .when_some(entry.speaker_label.clone(), |row, label| {
                        row.child(
                            div()
                                .id("turn-jump-rail-speaker-badge")
                                .flex_shrink_0()
                                .max_w(px(space::S9U + space::S9U))
                                .truncate()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::PILL))
                                .bg(rgb(palette.s2))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(label),
                        )
                    })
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
                    .child(
                        status_feedback
                            .map(|(msg, _)| msg.to_string())
                            .unwrap_or(body_text),
                    ),
            );

        let overlay = div()
            .id("turn-jump-rail-overlay")
            .flex()
            .items_start()
            .on_mouse_down_out(move |event, _, cx| {
                if !rail_hit_bounds.contains(&event.position) {
                    rail_for_outside.update(cx, |this, cx| {
                        this.close_immediately(cx);
                    });
                }
            })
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
                                if !this.card_focused {
                                    this.keyboard_exploring = false;
                                }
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
                                if !this.card_focused {
                                    this.keyboard_exploring = false;
                                }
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
                speaker_label: None,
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

        assert_eq!(conservative_reading_left(1440.0, Some(300.0)), 300.0);
        assert_eq!(conservative_reading_left(1440.0, Some(450.0)), 380.0);
        assert_eq!(conservative_reading_left(1440.0, None), 380.0);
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
        assert!(should_hold_hover_bridge(
            (40.0, 205.0),
            Some((36.0, 202.0)),
            (20.0, 200.0),
            56.0,
            150.0,
            250.0
        ));
        assert!(!should_hold_hover_bridge(
            (40.0, 220.0),
            Some((40.0, 200.0)),
            (20.0, 200.0),
            56.0,
            150.0,
            250.0
        ));
        assert!(!should_hold_hover_bridge(
            (35.0, 200.0),
            Some((40.0, 200.0)),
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
    fn representative_selection_and_pinned_explored_id_in_bucket() {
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

        let pinned = resolve_explored_entry_index(&entries, Some("t-0"), &slots[0]);
        assert_eq!(pinned, Some(0));
        assert_eq!(
            format_slot_heading(&slots[0], 0, "질문 0"),
            format!("{}–{} · 1  질문 0", slots[0].start + 1, slots[0].end)
        );
    }

    #[test]
    fn sanitize_rail_text_truncates_on_unicode_boundaries() {
        let cleaned = sanitize_rail_text("  첫 줄\n\n둘째   줄  ", 120);
        assert_eq!(cleaned, "첫 줄 둘째 줄");
        let truncated = sanitize_rail_text("가나다라마바사아자차", 4);
        assert_eq!(truncated, "가나다라…");
    }

    #[test]
    fn height_resize_recomputes_explored_slot_for_explored_id() {
        let entries = sample_entries(500);
        let range = RailRange { start: 0, end: 500 };
        let target_idx = 350;
        let target_id = "t-350";

        let tall_geom = compute_rail_layout(1440.0, 900.0, 0.0, 380.0, 500, false, false).unwrap();
        let short_geom = compute_rail_layout(1440.0, 200.0, 0.0, 380.0, 500, false, false).unwrap();
        assert!(tall_geom.slot_count > short_geom.slot_count);

        let tall_slot =
            resolve_explored_slot_for_id(&entries, range, target_id, tall_geom.slot_count).unwrap();
        let short_slot =
            resolve_explored_slot_for_id(&entries, range, target_id, short_geom.slot_count)
                .unwrap();
        assert_ne!(tall_slot, short_slot);

        let tall_slots = build_slots(&entries, range, &tall_geom, None, Some(tall_slot));
        assert!(
            tall_slots[tall_slot].start <= target_idx && target_idx < tall_slots[tall_slot].end
        );
        assert!(tall_slots[tall_slot].is_explored);

        let short_slots = build_slots(&entries, range, &short_geom, None, Some(short_slot));
        assert!(
            short_slots[short_slot].start <= target_idx && target_idx < short_slots[short_slot].end
        );
        assert!(short_slots[short_slot].is_explored);
        assert_eq!(
            resolve_explored_entry_index(&entries, Some(target_id), &short_slots[short_slot]),
            Some(target_idx)
        );
        assert_eq!(
            resolve_explored_slot_for_id(&entries, range, "missing", short_geom.slot_count),
            None
        );
        let sub_range = RailRange { start: 0, end: 100 };
        assert_eq!(
            resolve_explored_slot_for_id(&entries, sub_range, target_id, short_geom.slot_count),
            None
        );
    }

    #[test]
    fn speaker_badge_groups_deduplicates_and_summarizes_overflow() {
        assert_eq!(format_speaker_badge(&[]), None);
        assert_eq!(
            format_speaker_badge(&["  ".to_string(), "".to_string()]),
            None
        );
        assert_eq!(
            format_speaker_badge(&["알파".to_string(), "알파".to_string()]),
            Some("알파".to_string())
        );
        assert_eq!(
            format_speaker_badge(&["알파".to_string(), "베타".to_string(), "알파".to_string()]),
            Some("알파 · 베타".to_string())
        );
        assert_eq!(
            format_speaker_badge(&[
                "알파".to_string(),
                "베타".to_string(),
                "감마".to_string(),
                "델타".to_string(),
            ]),
            Some("알파 · 베타 +2".to_string())
        );
    }

    #[test]
    fn adjacent_turn_index_clamps_and_filters_bookmarked_only() {
        assert_eq!(adjacent_turn_index(&[], 0, 1, false), None);
        let mut entries = sample_entries(6);
        entries[1].bookmarked = true;
        entries[2].bookmarked = false;
        entries[4].bookmarked = true;

        assert_eq!(adjacent_turn_index(&entries, 0, -1, false), Some(0));
        assert_eq!(adjacent_turn_index(&entries, 0, 1, false), Some(1));
        assert_eq!(adjacent_turn_index(&entries, 5, 1, false), Some(5));
        assert_eq!(adjacent_turn_index(&entries, 3, -1, false), Some(2));

        assert_eq!(adjacent_turn_index(&entries, 0, 1, true), Some(1));
        assert_eq!(adjacent_turn_index(&entries, 1, 1, true), Some(4));
        assert_eq!(adjacent_turn_index(&entries, 4, 1, true), None);
        assert_eq!(adjacent_turn_index(&entries, 5, 1, true), None);
        assert_eq!(adjacent_turn_index(&entries, 5, -1, true), Some(4));
        assert_eq!(adjacent_turn_index(&entries, 4, -1, true), Some(1));
        assert_eq!(adjacent_turn_index(&entries, 1, -1, true), None);
        assert_eq!(adjacent_turn_index(&entries, 0, -1, true), None);
        assert_eq!(adjacent_turn_index(&entries, 1, 0, true), Some(1));
        assert_eq!(adjacent_turn_index(&entries, 0, 0, true), Some(1));

        for entry in &mut entries {
            entry.bookmarked = false;
        }
        assert_eq!(adjacent_turn_index(&entries, 2, 1, true), None);
        assert_eq!(adjacent_turn_index(&entries, 2, -1, true), None);
    }

    #[test]
    fn filtered_turn_entries_returns_only_bookmarked_turns_in_order() {
        let mut entries = sample_entries(5);
        entries[4].bookmarked = true;
        assert_eq!(filtered_turn_entries(&entries, false).len(), 5);
        let only_bm = filtered_turn_entries(&entries, true);
        let indices: Vec<usize> = only_bm.iter().map(|(ix, _)| *ix).collect();
        assert_eq!(indices, vec![2, 4]);
        for entry in &mut entries {
            entry.bookmarked = false;
        }
        assert!(filtered_turn_entries(&entries, true).is_empty());
    }

    #[test]
    fn return_state_handles_scope_switch_prepend_and_bottom_follow() {
        let mut slot: Option<RailReturnState> = None;

        record_return_state(&mut slot, "s-a".into(), false, Some("m1".into()), 10.0);
        record_return_state(&mut slot, "s-a".into(), false, Some("m2".into()), 0.0);
        assert_eq!(
            slot.as_ref().and_then(|s| s.anchor_item_id.as_deref()),
            Some("m1")
        );

        record_return_state(&mut slot, "s-b".into(), false, Some("b1".into()), 6.0);
        let b_target = resolve_return_target(&mut slot, "s-b", |id| (id == "b1").then_some(3));
        assert_eq!(
            b_target,
            Some(RailReturnTarget::Item {
                row_ix: 3,
                offset_in_item_px: 6.0,
            })
        );

        record_return_state(&mut slot, "s-a".into(), false, Some("m1".into()), 10.0);
        clear_return_state_if_scope_mismatch(&mut slot, Some("s-b"));
        assert!(slot.is_none());
        assert_eq!(resolve_return_target(&mut slot, "s-a", |_| Some(1)), None);

        record_return_state(&mut slot, "s-a".into(), false, Some("m2".into()), 12.0);
        let prepended = ["old-0", "old-1", "old-2", "m1", "m2", "m3"];
        assert_eq!(
            resolve_return_target(&mut slot, "s-a", |id| {
                prepended.iter().position(|item| *item == id)
            }),
            Some(RailReturnTarget::Item {
                row_ix: 4,
                offset_in_item_px: 12.0,
            })
        );

        record_return_state(&mut slot, "s-a".into(), true, None, 0.0);
        assert_eq!(
            resolve_return_target(&mut slot, "s-a", |_| Some(0)),
            Some(RailReturnTarget::Bottom)
        );
    }

    #[test]
    fn list_popover_max_height_clamps_to_remaining_height_at_400x380() {
        assert_eq!(compute_list_popover_max_height(0.0), 0.0);
        assert_eq!(compute_list_popover_max_height(-24.0), 0.0);
        assert_eq!(compute_list_popover_max_height(space::S2U), 0.0);
        assert_eq!(compute_list_popover_max_height(f32::NAN), 0.0);
        let remaining_400x380 = 50.0;
        let max_h = compute_list_popover_max_height(remaining_400x380);
        assert!(max_h < remaining_400x380);
        assert_eq!(max_h, remaining_400x380 - space::S3U);
    }

    #[test]
    fn turn_jump_shortcut_accepts_cmd_alt_and_ctrl_alt_arrows() {
        let cmd_alt = gpui::Modifiers {
            platform: true,
            alt: true,
            ..Default::default()
        };
        let ctrl_alt = gpui::Modifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        let shift_cmd_alt = gpui::Modifiers {
            platform: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        let both_cmd_ctrl_alt = gpui::Modifiers {
            platform: true,
            control: true,
            alt: true,
            ..Default::default()
        };
        assert_eq!(is_turn_jump_shortcut(&cmd_alt, "up"), Some(-1));
        assert_eq!(is_turn_jump_shortcut(&cmd_alt, "down"), Some(1));
        assert_eq!(is_turn_jump_shortcut(&ctrl_alt, "up"), Some(-1));
        assert_eq!(is_turn_jump_shortcut(&ctrl_alt, "down"), Some(1));
        assert_eq!(is_turn_jump_shortcut(&shift_cmd_alt, "up"), None);
        assert_eq!(is_turn_jump_shortcut(&both_cmd_ctrl_alt, "down"), None);
        assert_eq!(is_turn_jump_shortcut(&cmd_alt, "left"), None);
        assert_eq!(
            is_turn_jump_shortcut(&gpui::Modifiers::default(), "up"),
            None
        );
    }
}
