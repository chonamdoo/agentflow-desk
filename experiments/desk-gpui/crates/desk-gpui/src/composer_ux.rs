use std::path::{Path, PathBuf};

use gpui::{Bounds, Pixels, Point, Window, WrappedLine, px, rgb, size};

use crate::composer::{
    ComposerAttachment, MAX_COMPOSER_ATTACHMENT_BYTES, MAX_COMPOSER_ATTACHMENTS,
    MAX_COMPOSER_TOTAL_ATTACHMENT_BYTES, floor_char_boundary, hit_test_wrapped_lines,
};
use crate::theme::{ThemePalette, component_size, radius, space};

pub const ATTACHMENT_TRAY_HEIGHT_PX: f32 = space::S8U;
pub const ATTACHMENT_TRAY_GAP_TO_BODY_PX: f32 = space::S3U;
pub const ATTACHMENT_CARD_GAP_PX: f32 = space::S2U;
pub const ATTACHMENT_CARD_WIDTH_PX: f32 = 2.0 * space::S9U;
pub const ATTACHMENT_CARD_HEIGHT_PX: f32 = space::S8U;
pub const ATTACHMENT_THUMB_OFFSET_PX: f32 = space::S0_5U;
pub const ATTACHMENT_THUMB_SIZE_PX: f32 = component_size::CONTROL_LG;
pub const ATTACHMENT_INFO_X_PX: f32 =
    ATTACHMENT_THUMB_OFFSET_PX + ATTACHMENT_THUMB_SIZE_PX + space::S1_5U;
pub const ATTACHMENT_INFO_WIDTH_PX: f32 = component_size::CONTROL_LG;
pub const ATTACHMENT_BADGE_Y_PX: f32 = space::S1U;
pub const ATTACHMENT_BADGE_WIDTH_PX: f32 = space::S6U;
pub const ATTACHMENT_BADGE_HEIGHT_PX: f32 = space::S5U;
pub const ATTACHMENT_NAME_Y_PX: f32 =
    ATTACHMENT_BADGE_Y_PX + ATTACHMENT_BADGE_HEIGHT_PX + space::S0_5U;
pub const ATTACHMENT_NAME_HEIGHT_PX: f32 = space::S4U + space::S0_5U;
pub const ATTACHMENT_REMOVE_X_PX: f32 =
    ATTACHMENT_CARD_WIDTH_PX - component_size::CONTROL_LG - space::S0_5U;
pub const ATTACHMENT_REMOVE_Y_PX: f32 = space::S0_5U;
pub const ATTACHMENT_REMOVE_SIZE_PX: f32 = component_size::CONTROL_LG;
pub const INLINE_CHIP_HEIGHT_PX: f32 = space::S5U;
pub const INLINE_CHIP_PAD_X_PX: f32 = space::S1_5U;
pub const INLINE_CHIP_OUTER_MARGIN_PX: f32 = space::S0_5U;
pub const DROP_INDICATOR_WIDTH_PX: f32 = space::S0_5U;
pub const DROP_INDICATOR_HEIGHT_PX: f32 = space::S5U;

pub const IME_DROP_REJECTED_NOTICE_KO: &str = "글자 입력을 마친 뒤 다시 붙여 주세요";

pub const MAX_UNDO_STACK: usize = 100;

pub const EFFORT_ORDER: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

pub fn is_numberable_image_mime(media_type: &str) -> bool {
    let normalized = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn intersection_area(self, other: RectF) -> f32 {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 <= x0 || y1 <= y0 {
            0.0
        } else {
            (x1 - x0) * (y1 - y0)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrayCardGeometry {
    pub index: usize,
    pub image_number: Option<usize>,
    pub card: RectF,
    pub thumb: RectF,
    pub badge: Option<RectF>,
    pub name: RectF,
    pub remove_btn: RectF,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttachmentTrayGeometry {
    pub tray: RectF,
    pub body_top: f32,
    pub gap_to_body: f32,
    pub required_width: f32,
    pub cards: Vec<TrayCardGeometry>,
}

pub fn compute_attachment_tray_geometry(
    origin_x: f32,
    origin_y: f32,
    image_numbers: &[Option<usize>],
) -> AttachmentTrayGeometry {
    if image_numbers.is_empty() {
        return AttachmentTrayGeometry {
            tray: RectF::new(origin_x, origin_y, 0.0, 0.0),
            body_top: origin_y,
            gap_to_body: 0.0,
            required_width: 0.0,
            cards: Vec::new(),
        };
    }
    let count = image_numbers.len();
    let required_width = (count as f32) * ATTACHMENT_CARD_WIDTH_PX
        + ((count.saturating_sub(1)) as f32) * ATTACHMENT_CARD_GAP_PX;
    let mut cards = Vec::with_capacity(count);
    for (index, image_number) in image_numbers.iter().copied().enumerate() {
        let cx = origin_x + (index as f32) * (ATTACHMENT_CARD_WIDTH_PX + ATTACHMENT_CARD_GAP_PX);
        let cy = origin_y;
        let card = RectF::new(cx, cy, ATTACHMENT_CARD_WIDTH_PX, ATTACHMENT_CARD_HEIGHT_PX);
        let thumb = RectF::new(
            cx + ATTACHMENT_THUMB_OFFSET_PX,
            cy + ATTACHMENT_THUMB_OFFSET_PX,
            ATTACHMENT_THUMB_SIZE_PX,
            ATTACHMENT_THUMB_SIZE_PX,
        );
        let badge = image_number.map(|_| {
            RectF::new(
                cx + ATTACHMENT_INFO_X_PX,
                cy + ATTACHMENT_BADGE_Y_PX,
                ATTACHMENT_BADGE_WIDTH_PX,
                ATTACHMENT_BADGE_HEIGHT_PX,
            )
        });
        let name = RectF::new(
            cx + ATTACHMENT_INFO_X_PX,
            cy + ATTACHMENT_NAME_Y_PX,
            ATTACHMENT_INFO_WIDTH_PX,
            ATTACHMENT_NAME_HEIGHT_PX,
        );
        let remove_btn = RectF::new(
            cx + ATTACHMENT_REMOVE_X_PX,
            cy + ATTACHMENT_REMOVE_Y_PX,
            ATTACHMENT_REMOVE_SIZE_PX,
            ATTACHMENT_REMOVE_SIZE_PX,
        );
        cards.push(TrayCardGeometry {
            index,
            image_number,
            card,
            thumb,
            badge,
            name,
            remove_btn,
        });
    }
    let tray = RectF::new(
        origin_x,
        origin_y,
        required_width,
        ATTACHMENT_TRAY_HEIGHT_PX,
    );
    AttachmentTrayGeometry {
        tray,
        body_top: origin_y + ATTACHMENT_TRAY_HEIGHT_PX + ATTACHMENT_TRAY_GAP_TO_BODY_PX,
        gap_to_body: ATTACHMENT_TRAY_GAP_TO_BODY_PX,
        required_width,
        cards,
    }
}

pub fn compute_inline_chip_rect(
    x: f32,
    line_y: f32,
    line_height: f32,
    text_advance_w: f32,
) -> RectF {
    let w = text_advance_w.max(0.0).ceil() + 2.0 * INLINE_CHIP_PAD_X_PX;
    let y = line_y + (line_height - INLINE_CHIP_HEIGHT_PX) / 2.0;
    RectF::new(x, y, w, INLINE_CHIP_HEIGHT_PX)
}

pub fn compute_drop_indicator_rect_outside(
    boundary_x: f32,
    line_y: f32,
    line_height: f32,
    min_x: f32,
    max_x: f32,
    chip_on_left: bool,
    chip_on_right: bool,
) -> RectF {
    let raw_left = match (chip_on_left, chip_on_right) {
        (false, true) => boundary_x - DROP_INDICATOR_WIDTH_PX,
        (true, false) => boundary_x,
        _ => boundary_x - DROP_INDICATOR_WIDTH_PX / 2.0,
    };
    let clamped_left = raw_left.clamp(min_x, (max_x - DROP_INDICATOR_WIDTH_PX).max(min_x));
    let y = line_y + (line_height - DROP_INDICATOR_HEIGHT_PX) / 2.0;
    RectF::new(
        clamped_left,
        y,
        DROP_INDICATOR_WIDTH_PX,
        DROP_INDICATOR_HEIGHT_PX,
    )
}

pub fn compute_drop_indicator_rect(
    boundary_x: f32,
    line_y: f32,
    line_height: f32,
    min_x: f32,
    max_x: f32,
) -> RectF {
    compute_drop_indicator_rect_outside(boundary_x, line_y, line_height, min_x, max_x, false, false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutRunKind {
    Text { text: String },
    Chip { id: u64, display_len: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSegment {
    pub utf8_start: usize,
    pub utf8_end: usize,
    pub x: f32,
    pub width: f32,
    pub line_index: usize,
    pub kind: LayoutRunKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitTestOutcome {
    pub utf8_offset: usize,
    pub line_index: usize,
    pub line_y: f32,
    pub boundary_x: f32,
}

pub fn hit_test_layout_segments(
    segments: &[LayoutSegment],
    line_height: f32,
    origin_x: f32,
    start_y: f32,
    cursor_x: f32,
    cursor_y: f32,
) -> HitTestOutcome {
    if segments.is_empty() {
        return HitTestOutcome {
            utf8_offset: 0,
            line_index: 0,
            line_y: start_y,
            boundary_x: origin_x,
        };
    }
    let max_line = segments.iter().map(|s| s.line_index).max().unwrap_or(0);
    let target_line = if cursor_y < start_y {
        0
    } else {
        let rel_row = ((cursor_y - start_y) / line_height.max(1.0)).floor() as usize;
        rel_row.min(max_line)
    };
    let line_y = start_y + (target_line as f32) * line_height;
    let line_segs: Vec<&LayoutSegment> = segments
        .iter()
        .filter(|s| s.line_index == target_line)
        .collect();
    let Some(first) = line_segs.first() else {
        let last = segments.last().expect("non-empty segments");
        return HitTestOutcome {
            utf8_offset: last.utf8_end,
            line_index: last.line_index,
            line_y: start_y + (last.line_index as f32) * line_height,
            boundary_x: last.x + last.width,
        };
    };
    if cursor_x <= first.x {
        return HitTestOutcome {
            utf8_offset: first.utf8_start,
            line_index: target_line,
            line_y,
            boundary_x: first.x,
        };
    }
    for seg in &line_segs {
        let seg_right = seg.x + seg.width;
        if cursor_x <= seg_right {
            match &seg.kind {
                LayoutRunKind::Chip { .. } => {
                    let mid = seg.x + seg.width * 0.5;
                    if cursor_x < mid {
                        return HitTestOutcome {
                            utf8_offset: seg.utf8_start,
                            line_index: target_line,
                            line_y,
                            boundary_x: seg.x,
                        };
                    } else {
                        return HitTestOutcome {
                            utf8_offset: seg.utf8_end,
                            line_index: target_line,
                            line_y,
                            boundary_x: seg_right,
                        };
                    }
                }
                LayoutRunKind::Text { text } => {
                    let chars: Vec<(usize, char)> = text.char_indices().collect();
                    if chars.is_empty() || seg.width <= 0.0 {
                        return HitTestOutcome {
                            utf8_offset: seg.utf8_start,
                            line_index: target_line,
                            line_y,
                            boundary_x: seg.x,
                        };
                    }
                    let count = chars.len();
                    let char_w = seg.width / (count as f32);
                    let rel = (cursor_x - seg.x).max(0.0);
                    let idx = (rel / char_w).floor() as usize;
                    if idx >= count {
                        return HitTestOutcome {
                            utf8_offset: seg.utf8_end,
                            line_index: target_line,
                            line_y,
                            boundary_x: seg_right,
                        };
                    }
                    let char_left = seg.x + (idx as f32) * char_w;
                    let mid = char_left + char_w * 0.5;
                    if cursor_x < mid {
                        return HitTestOutcome {
                            utf8_offset: seg.utf8_start + chars[idx].0,
                            line_index: target_line,
                            line_y,
                            boundary_x: char_left,
                        };
                    }
                    let next_local = chars.get(idx + 1).map(|(b, _)| *b).unwrap_or(text.len());
                    return HitTestOutcome {
                        utf8_offset: seg.utf8_start + next_local,
                        line_index: target_line,
                        line_y,
                        boundary_x: char_left + char_w,
                    };
                }
            }
        }
    }
    let last = line_segs.last().expect("non-empty line");
    HitTestOutcome {
        utf8_offset: last.utf8_end,
        line_index: target_line,
        line_y,
        boundary_x: last.x + last.width,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipSpan {
    pub id: u64,
    pub rank: usize,
    pub start: usize,
    pub end: usize,
    pub name: String,
}

pub fn snap_offset_for_chip_spans(utf8_offset: usize, spans: &[ChipSpan]) -> usize {
    for span in spans {
        if utf8_offset > span.start && utf8_offset < span.end {
            let dist_left = utf8_offset - span.start;
            let dist_right = span.end - utf8_offset;
            return if dist_left <= dist_right {
                span.start
            } else {
                span.end
            };
        }
    }
    utf8_offset
}

pub fn hit_test_wrapped_lines_with_chips(
    text: &str,
    lines: &[WrappedLine],
    spans: &[ChipSpan],
    origin_x: Pixels,
    start_y: Pixels,
    line_height: Pixels,
    position: Point<Pixels>,
) -> usize {
    let raw = hit_test_wrapped_lines(text, lines, origin_x, start_y, line_height, position);
    floor_char_boundary(text, snap_offset_for_chip_spans(raw, spans))
}

pub fn chip_indicator_position(
    text: &str,
    utf8_offset: usize,
    lines: &[WrappedLine],
    origin_x: Pixels,
    start_y: Pixels,
    line_height: Pixels,
) -> Point<Pixels> {
    crate::composer::compute_wrapped_caret(
        text,
        utf8_offset,
        lines,
        gpui::point(origin_x, start_y),
        line_height,
    )
}

pub fn chip_adjacent_sides(utf8_offset: usize, spans: &[ChipSpan]) -> (bool, bool) {
    let chip_on_left = spans.iter().any(|s| s.end == utf8_offset);
    let chip_on_right = spans.iter().any(|s| s.start == utf8_offset);
    (chip_on_left, chip_on_right)
}

pub fn inset_chip_horizontal_span(x0: f32, x1: f32, origin_x: f32) -> (f32, f32) {
    let raw_w = (x1 - x0).max(0.0);
    let left_inset = if (x0 - origin_x).abs() < 0.01 {
        DROP_INDICATOR_WIDTH_PX
    } else {
        DROP_INDICATOR_WIDTH_PX / 2.0
    };
    let right_inset = DROP_INDICATOR_WIDTH_PX / 2.0;
    let total_inset = left_inset + right_inset;
    if raw_w > total_inset {
        (x0 + left_inset, raw_w - total_inset)
    } else {
        (x0, raw_w)
    }
}

pub fn chip_rects_in_wrapped_lines(
    text: &str,
    lines: &[WrappedLine],
    spans: &[ChipSpan],
    origin_x: Pixels,
    start_y: Pixels,
    line_height: Pixels,
) -> Vec<(ChipSpan, RectF)> {
    if text.is_empty() || lines.is_empty() || spans.is_empty() {
        return Vec::new();
    }
    let lh = f32::from(line_height);
    let ox = f32::from(origin_x);
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        let p_start = crate::composer::compute_wrapped_caret(
            text,
            span.start,
            lines,
            gpui::point(origin_x, start_y),
            line_height,
        );
        let p_end = crate::composer::compute_wrapped_caret(
            text,
            span.end,
            lines,
            gpui::point(origin_x, start_y),
            line_height,
        );
        let sy = f32::from(p_start.y);
        let ey = f32::from(p_end.y);
        if (sy - ey).abs() <= lh * 0.25 {
            let x0 = f32::from(p_start.x).min(f32::from(p_end.x));
            let x1 = f32::from(p_start.x).max(f32::from(p_end.x));
            let clamped_x1 = x0 + (x1 - x0).max(INLINE_CHIP_HEIGHT_PX);
            let (adj_x, adj_w) = inset_chip_horizontal_span(x0, clamped_x1, ox);
            out.push((
                span.clone(),
                RectF::new(
                    adj_x,
                    sy + (lh - INLINE_CHIP_HEIGHT_PX) / 2.0,
                    adj_w,
                    INLINE_CHIP_HEIGHT_PX,
                ),
            ));
        } else {
            let mut byte_offset = 0usize;
            let mut y = f32::from(start_y);
            let row_top_offset = (lh - INLINE_CHIP_HEIGHT_PX) / 2.0;
            for (seg, line) in text.split('\n').zip(lines.iter()) {
                let seg_end = byte_offset + seg.len();
                let line_h = f32::from(line.size(line_height).height);
                let overlap_start = span.start.max(byte_offset);
                let overlap_end = span.end.min(seg_end);
                if overlap_start < overlap_end {
                    let local_s = (overlap_start - byte_offset).min(line.len());
                    let local_e = (overlap_end - byte_offset).min(line.len());
                    let ps = line
                        .position_for_index(local_s, line_height)
                        .unwrap_or_else(|| gpui::point(px(0.0), px(0.0)));
                    let pe = line
                        .position_for_index(local_e, line_height)
                        .unwrap_or_else(|| gpui::point(line.width(), px(0.0)));
                    let ps_y = f32::from(ps.y);
                    let pe_y = f32::from(pe.y);
                    let row_w = f32::from(line.width()).max(INLINE_CHIP_HEIGHT_PX);
                    let mut row_y = ps_y;
                    let mut row_idx = 0usize;
                    while row_y <= pe_y + lh * 0.25 && row_idx < 16 {
                        let rx0 = if (row_y - ps_y).abs() <= lh * 0.25 {
                            ox + f32::from(ps.x)
                        } else {
                            ox
                        };
                        let rx1 = if (row_y - pe_y).abs() <= lh * 0.25 {
                            ox + f32::from(pe.x)
                        } else {
                            ox + row_w
                        };
                        if rx1 > rx0 {
                            let (adj_x, adj_w) = inset_chip_horizontal_span(rx0, rx1, ox);
                            out.push((
                                span.clone(),
                                RectF::new(
                                    adj_x,
                                    y + row_y + row_top_offset,
                                    adj_w,
                                    INLINE_CHIP_HEIGHT_PX,
                                ),
                            ));
                        }
                        row_y += lh;
                        row_idx += 1;
                    }
                }
                y += line_h;
                byte_offset = seg_end + 1;
            }
        }
    }
    out
}

pub fn paint_inline_chips_and_drop_indicator(
    text: &str,
    lines: &[WrappedLine],
    spans: &[ChipSpan],
    drop_indicator: Option<RectF>,
    drag_active: bool,
    origin_x: Pixels,
    start_y: Pixels,
    line_height: Pixels,
    palette: &ThemePalette,
    window: &mut Window,
) {
    for (_, rect) in chip_rects_in_wrapped_lines(text, lines, spans, origin_x, start_y, line_height)
    {
        window.paint_quad(gpui::quad(
            Bounds::new(
                gpui::point(px(rect.x), px(rect.y)),
                size(px(rect.w), px(rect.h)),
            ),
            px(radius::SM),
            rgb(palette.s3),
            gpui::Edges::default(),
            crate::theme::transparent(),
            gpui::BorderStyle::default(),
        ));
    }
    if drag_active && let Some(indicator) = drop_indicator {
        window.paint_quad(gpui::fill(
            Bounds::new(
                gpui::point(px(indicator.x), px(indicator.y)),
                size(px(indicator.w), px(indicator.h)),
            ),
            rgb(palette.fg),
        ));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedAttachment {
    pub id: u64,
    pub attachment: ComposerAttachment,
    pub numberable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftPart {
    Text(String),
    Chip(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ComposerSnapshot {
    parts: Vec<DraftPart>,
    attachments: Vec<TrackedAttachment>,
    selection: (usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropOutcome {
    pub added_count: usize,
    pub rejected_count: usize,
    pub inserted_chip_ids: Vec<u64>,
    pub errors: Vec<String>,
    pub new_cursor_utf8: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveOutcome {
    pub removed_id: u64,
    pub removed_number: Option<usize>,
    pub remaining_images: usize,
    pub removed_path: PathBuf,
    pub announcement_ko: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ComposerInlineState {
    parts: Vec<DraftPart>,
    attachments: Vec<TrackedAttachment>,
    selection: (usize, usize),
    undo_stack: Vec<ComposerSnapshot>,
    redo_stack: Vec<ComposerSnapshot>,
    ime_base_snapshot: Option<ComposerSnapshot>,
    ime_marked_range: Option<std::ops::Range<usize>>,
    next_id: u64,
    rev: u64,
    drag_hover_utf8: Option<usize>,
    drag_indicator: Option<RectF>,
    last_plain_insert_cursor: Option<usize>,
}

impl Default for ComposerInlineState {
    fn default() -> Self {
        Self::new()
    }
}

impl ComposerInlineState {
    pub fn new() -> Self {
        Self {
            parts: Vec::new(),
            attachments: Vec::new(),
            selection: (0, 0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            ime_base_snapshot: None,
            ime_marked_range: None,
            next_id: 1,
            rev: 0,
            drag_hover_utf8: None,
            drag_indicator: None,
            last_plain_insert_cursor: None,
        }
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn attachments(&self) -> &[TrackedAttachment] {
        &self.attachments
    }

    pub fn references_attachment_path(&self, path: &Path) -> bool {
        self.attachments.iter().any(|a| a.attachment.path == path)
            || self
                .undo_stack
                .iter()
                .chain(self.redo_stack.iter())
                .chain(self.ime_base_snapshot.iter())
                .any(|snap| snap.attachments.iter().any(|a| a.attachment.path == path))
    }

    pub fn attachment_items(&self) -> Vec<ComposerAttachment> {
        self.attachments
            .iter()
            .map(|t| t.attachment.clone())
            .collect()
    }

    pub fn selection(&self) -> (usize, usize) {
        self.selection
    }

    pub fn set_selection(&mut self, anchor_utf8: usize, focus_utf8: usize) {
        let len = self.serialize_text().len();
        self.selection = (anchor_utf8.min(len), focus_utf8.min(len));
    }

    pub fn drag_hover_utf8(&self) -> Option<usize> {
        self.drag_hover_utf8
    }

    pub fn drag_indicator(&self) -> Option<RectF> {
        self.drag_indicator
    }

    pub fn set_drag_hover(&mut self, utf8_offset: Option<usize>, indicator: Option<RectF>) {
        match utf8_offset {
            Some(offset) => {
                let len = self.serialize_text().len();
                let snapped = snap_offset_for_chip_spans(offset.min(len), &self.chip_spans());
                self.drag_hover_utf8 = Some(snapped);
                self.drag_indicator = indicator;
            }
            None => self.clear_drag_hover(),
        }
    }

    pub fn clear_drag_hover(&mut self) {
        self.drag_hover_utf8 = None;
        self.drag_indicator = None;
    }

    pub fn image_numbers(&self) -> Vec<Option<usize>> {
        let mut next_rank = 1usize;
        self.attachments
            .iter()
            .map(|att| {
                if att.numberable {
                    let r = next_rank;
                    next_rank += 1;
                    Some(r)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn numberable_image_count(&self) -> usize {
        self.attachments.iter().filter(|a| a.numberable).count()
    }

    pub fn rank_of(&self, id: u64) -> Option<usize> {
        let mut next_rank = 1usize;
        for att in &self.attachments {
            if att.numberable {
                if att.id == id {
                    return Some(next_rank);
                }
                next_rank += 1;
            }
        }
        None
    }

    pub fn serialize_text(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                DraftPart::Text(s) => out.push_str(s),
                DraftPart::Chip(id) => {
                    if let Some(rank) = self.rank_of(*id) {
                        out.push_str(&format!("[Image #{rank}]"));
                    }
                }
            }
        }
        out
    }

    pub fn serialize_wire_payload(&self) -> (String, Vec<ComposerAttachment>) {
        (self.serialize_text(), self.attachment_items())
    }

    pub fn chip_spans(&self) -> Vec<ChipSpan> {
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        for part in &self.parts {
            match part {
                DraftPart::Text(s) => cursor += s.len(),
                DraftPart::Chip(id) => {
                    if let Some(rank) = self.rank_of(*id) {
                        let marker = format!("[Image #{rank}]");
                        let end = cursor + marker.len();
                        let name = self
                            .attachments
                            .iter()
                            .find(|a| a.id == *id)
                            .map(|a| a.attachment.name.clone())
                            .unwrap_or_default();
                        spans.push(ChipSpan {
                            id: *id,
                            rank,
                            start: cursor,
                            end,
                            name,
                        });
                        cursor = end;
                    }
                }
            }
        }
        spans
    }

    pub fn is_empty_for_shortcut(
        &self,
        raw_text_len: usize,
        attachment_count: usize,
        pending_attachments: usize,
        selection_collapsed: bool,
        ime_composing: bool,
    ) -> bool {
        raw_text_len == 0
            && attachment_count == 0
            && pending_attachments == 0
            && selection_collapsed
            && !ime_composing
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    fn snapshot(&self) -> ComposerSnapshot {
        ComposerSnapshot {
            parts: self.parts.clone(),
            attachments: self.attachments.clone(),
            selection: self.selection,
        }
    }

    fn push_undo(&mut self) {
        self.last_plain_insert_cursor = None;
        self.push_undo_snapshot(self.snapshot());
    }

    fn push_undo_snapshot(&mut self, snap: ComposerSnapshot) {
        self.undo_stack.push(snap);
        if self.undo_stack.len() > MAX_UNDO_STACK {
            let overflow = self.undo_stack.len() - MAX_UNDO_STACK;
            self.undo_stack.drain(0..overflow);
        }
        self.redo_stack.clear();
    }

    fn normalize_parts(&mut self) {
        let mut merged: Vec<DraftPart> = Vec::with_capacity(self.parts.len());
        for part in self.parts.drain(..) {
            match part {
                DraftPart::Text(s) if s.is_empty() => {}
                DraftPart::Text(s) => {
                    if let Some(DraftPart::Text(prev)) = merged.last_mut() {
                        prev.push_str(&s);
                    } else {
                        merged.push(DraftPart::Text(s));
                    }
                }
                DraftPart::Chip(id) => {
                    if self.attachments.iter().any(|a| a.id == id && a.numberable) {
                        merged.push(DraftPart::Chip(id));
                    }
                }
            }
        }
        self.parts = merged;
    }

    pub fn drop_attachments_at(
        &mut self,
        utf8_offset: usize,
        incoming: Vec<ComposerAttachment>,
        ime_composing: bool,
    ) -> DropOutcome {
        self.clear_drag_hover();
        if ime_composing {
            return DropOutcome {
                added_count: 0,
                rejected_count: incoming.len(),
                inserted_chip_ids: Vec::new(),
                errors: vec![IME_DROP_REJECTED_NOTICE_KO.to_string()],
                new_cursor_utf8: self.selection.1,
            };
        }
        let mut accepted = Vec::new();
        let mut errors = Vec::new();
        let mut rejected_count = 0usize;
        let mut count_limit_rejected = 0usize;
        let mut current_total: u64 = self
            .attachments
            .iter()
            .map(|a| a.attachment.size_bytes)
            .sum();
        let mut current_count = self.attachments.len();
        let mut seen_paths: Vec<PathBuf> = self
            .attachments
            .iter()
            .map(|a| a.attachment.path.clone())
            .collect();

        for att in incoming {
            if att.size_bytes == 0 {
                rejected_count += 1;
                errors.push(format!("빈 파일은 첨부할 수 없습니다: {}", att.name));
                continue;
            }
            if att.size_bytes > MAX_COMPOSER_ATTACHMENT_BYTES {
                rejected_count += 1;
                errors.push(format!("8MB 이하 파일만 첨부할 수 있습니다: {}", att.name));
                continue;
            }
            if seen_paths.contains(&att.path) {
                continue;
            }
            if current_count >= MAX_COMPOSER_ATTACHMENTS {
                rejected_count += 1;
                count_limit_rejected += 1;
                continue;
            }
            if current_total.saturating_add(att.size_bytes) > MAX_COMPOSER_TOTAL_ATTACHMENT_BYTES {
                rejected_count += 1;
                errors.push(format!(
                    "첨부 파일 합계는 12MB 이하만 가능합니다: {}",
                    att.name
                ));
                continue;
            }
            seen_paths.push(att.path.clone());
            current_total = current_total.saturating_add(att.size_bytes);
            current_count += 1;
            accepted.push(att);
        }
        if count_limit_rejected > 0 {
            errors.push(format!(
                "파일은 4개까지 붙일 수 있어요. {count_limit_rejected}개는 붙이지 못했어요."
            ));
        }
        if accepted.is_empty() {
            return DropOutcome {
                added_count: 0,
                rejected_count,
                inserted_chip_ids: Vec::new(),
                errors,
                new_cursor_utf8: self.selection.1,
            };
        }

        self.push_undo();
        let prev_text = self.serialize_text();
        let char_aligned = floor_char_boundary(&prev_text, utf8_offset.min(prev_text.len()));
        let clamped_offset = snap_offset_for_chip_spans(char_aligned, &self.chip_spans());

        let added_count = accepted.len();
        let mut inserted_chip_ids = Vec::new();
        for att in accepted {
            let id = self.next_id;
            self.next_id += 1;
            let numberable = is_numberable_image_mime(&att.media_type);
            self.attachments.push(TrackedAttachment {
                id,
                attachment: att,
                numberable,
            });
            if numberable {
                inserted_chip_ids.push(id);
            }
        }

        let mut new_cursor = self.selection.1;
        if !inserted_chip_ids.is_empty() {
            let chip_parts: Vec<DraftPart> = inserted_chip_ids
                .iter()
                .copied()
                .map(DraftPart::Chip)
                .collect();
            let inserted_len: usize = inserted_chip_ids
                .iter()
                .filter_map(|id| self.rank_of(*id))
                .map(|r| format!("[Image #{r}]").len())
                .sum();
            self.insert_parts_at_utf8(clamped_offset, chip_parts);
            new_cursor = clamped_offset + inserted_len;
            self.selection = (new_cursor, new_cursor);
        }
        self.normalize_parts();
        self.rev += 1;

        DropOutcome {
            added_count,
            rejected_count,
            inserted_chip_ids,
            errors,
            new_cursor_utf8: new_cursor,
        }
    }

    fn insert_parts_at_utf8(&mut self, offset: usize, incoming: Vec<DraftPart>) {
        if incoming.is_empty() {
            return;
        }
        let spans = self.chip_spans();
        let safe_offset = snap_offset_for_chip_spans(offset, &spans);
        let mut out = Vec::with_capacity(self.parts.len() + incoming.len() + 2);
        let mut cursor = 0usize;
        let mut inserted = false;
        let old_parts = std::mem::take(&mut self.parts);
        for part in old_parts {
            match part {
                DraftPart::Text(s) => {
                    let end = cursor + s.len();
                    if !inserted && safe_offset >= cursor && safe_offset <= end {
                        let local = floor_char_boundary(&s, safe_offset - cursor);
                        let (left, right) = s.split_at(local);
                        if !left.is_empty() {
                            out.push(DraftPart::Text(left.to_string()));
                        }
                        out.extend(incoming.clone());
                        if !right.is_empty() {
                            out.push(DraftPart::Text(right.to_string()));
                        }
                        inserted = true;
                    } else {
                        out.push(DraftPart::Text(s));
                    }
                    cursor = end;
                }
                DraftPart::Chip(id) => {
                    let chip_len = self
                        .rank_of(id)
                        .map(|r| format!("[Image #{r}]").len())
                        .unwrap_or(0);
                    if !inserted && safe_offset == cursor {
                        out.extend(incoming.clone());
                        inserted = true;
                    }
                    out.push(DraftPart::Chip(id));
                    cursor += chip_len;
                }
            }
        }
        if !inserted {
            out.extend(incoming);
        }
        self.parts = out;
    }

    pub fn remove_by_path(&mut self, path: &Path) -> Option<RemoveOutcome> {
        let id = self
            .attachments
            .iter()
            .find(|a| a.attachment.path == path)
            .map(|a| a.id)?;
        self.remove_by_id(id)
    }

    pub fn remove_by_id(&mut self, id: u64) -> Option<RemoveOutcome> {
        let pos = self.attachments.iter().position(|a| a.id == id)?;
        let removed_number = self.rank_of(id);
        let removed_span = self.chip_spans().into_iter().find(|s| s.id == id);
        self.push_undo();
        let removed = self.attachments.remove(pos);
        self.parts
            .retain(|p| !matches!(p, DraftPart::Chip(cid) if *cid == id));
        if let Some(span) = removed_span {
            let delta = span.end - span.start;
            let adjust = |pt: usize| {
                if pt <= span.start {
                    pt
                } else if pt >= span.end {
                    pt.saturating_sub(delta)
                } else {
                    span.start
                }
            };
            self.selection = (adjust(self.selection.0), adjust(self.selection.1));
        }
        self.normalize_parts();
        let remaining_images = self.numberable_image_count();
        let announcement_ko = removed_number
            .map(|num| format!("이미지 {num}를 뺐어요. 이미지 {remaining_images}장이 남았어요."));
        self.rev += 1;
        Some(RemoveOutcome {
            removed_id: id,
            removed_number,
            remaining_images,
            removed_path: removed.attachment.path,
            announcement_ko,
        })
    }

    pub fn apply_edit_range(
        &mut self,
        start_utf8: usize,
        end_utf8: usize,
        replacement: &str,
        new_selection: (usize, usize),
    ) -> Vec<PathBuf> {
        let pre_sel = self.selection;
        self.apply_edit_range_inner(
            start_utf8,
            end_utf8,
            replacement,
            pre_sel,
            new_selection,
            true,
        )
        .0
    }

    pub fn apply_edit_range_with_pre_selection(
        &mut self,
        start_utf8: usize,
        end_utf8: usize,
        replacement: &str,
        pre_selection: (usize, usize),
        new_selection: (usize, usize),
    ) -> Vec<PathBuf> {
        self.apply_edit_range_inner(
            start_utf8,
            end_utf8,
            replacement,
            pre_selection,
            new_selection,
            true,
        )
        .0
    }

    pub fn apply_ime_edit_range(
        &mut self,
        start_utf8: usize,
        end_utf8: usize,
        replacement: &str,
        pre_selection: (usize, usize),
        new_selection: (usize, usize),
        replacing_marked: bool,
        next_composing: bool,
    ) -> Vec<PathBuf> {
        if self.ime_base_snapshot.is_none() {
            let prev = self.serialize_text();
            let clamped_pre = (
                floor_char_boundary(&prev, pre_selection.0.min(prev.len())),
                floor_char_boundary(&prev, pre_selection.1.min(prev.len())),
            );
            self.ime_base_snapshot = Some(ComposerSnapshot {
                parts: self.parts.clone(),
                attachments: self.attachments.clone(),
                selection: clamped_pre,
            });
        }
        let (eff_start, eff_end) =
            if replacing_marked && let Some(marked) = self.ime_marked_range.clone() {
                (marked.start, marked.end)
            } else {
                (start_utf8, end_utf8)
            };
        let (removed_paths, applied_start) = self.apply_edit_range_inner(
            eff_start,
            eff_end,
            replacement,
            pre_selection,
            new_selection,
            false,
        );
        if next_composing && !replacement.is_empty() {
            let text_len = self.serialize_text().len();
            let m_start = applied_start.min(text_len);
            let m_end = applied_start
                .saturating_add(replacement.len())
                .min(text_len);
            self.ime_marked_range = Some(m_start..m_end);
            if replacing_marked && (eff_start != start_utf8 || eff_end != end_utf8) {
                let snapped = snap_offset_for_chip_spans(m_end, &self.chip_spans());
                self.selection = (snapped, snapped);
            }
        } else {
            self.ime_marked_range = None;
            let sel = if replacing_marked
                && (eff_start != start_utf8 || eff_end != end_utf8)
                && (!next_composing || replacement.is_empty())
            {
                let end = applied_start.saturating_add(replacement.len());
                (end, end)
            } else {
                self.selection
            };
            self.commit_ime_composition(sel);
        }
        removed_paths
    }

    pub fn finish_composition(&mut self, post_selection: (usize, usize)) -> bool {
        let marked_end = self.ime_marked_range.take().map(|r| (r.end, r.end));
        let sel = marked_end.unwrap_or(post_selection);
        self.commit_ime_composition(sel)
    }

    pub fn is_ime_batch_active(&self) -> bool {
        self.ime_base_snapshot.is_some()
    }

    fn commit_ime_composition(&mut self, post_selection: (usize, usize)) -> bool {
        let text = self.serialize_text();
        let spans = self.chip_spans();
        let clamped_a = snap_offset_for_chip_spans(
            floor_char_boundary(&text, post_selection.0.min(text.len())),
            &spans,
        );
        let clamped_h = snap_offset_for_chip_spans(
            floor_char_boundary(&text, post_selection.1.min(text.len())),
            &spans,
        );
        self.selection = (clamped_a, clamped_h);
        let Some(base) = self.ime_base_snapshot.take() else {
            return false;
        };
        if base.parts != self.parts || base.attachments != self.attachments {
            self.last_plain_insert_cursor = None;
            self.push_undo_snapshot(base);
            true
        } else {
            false
        }
    }

    fn apply_edit_range_inner(
        &mut self,
        start_utf8: usize,
        end_utf8: usize,
        replacement: &str,
        pre_selection: (usize, usize),
        new_selection: (usize, usize),
        record_undo: bool,
    ) -> (Vec<PathBuf>, usize) {
        let prev = self.serialize_text();
        let raw_start = floor_char_boundary(&prev, start_utf8.min(end_utf8).min(prev.len()));
        let raw_end = floor_char_boundary(&prev, start_utf8.max(end_utf8).min(prev.len()));
        let spans = self.chip_spans();
        let mut range_start = raw_start;
        let mut range_end = raw_end;
        let mut overlaps_chip = false;
        if raw_start == raw_end {
            for span in &spans {
                if raw_start > span.start && raw_start < span.end {
                    range_start = span.start;
                    range_end = span.end;
                    overlaps_chip = true;
                    break;
                }
            }
        } else {
            for span in &spans {
                if raw_start < span.end && raw_end > span.start {
                    range_start = range_start.min(span.start);
                    range_end = range_end.max(span.end);
                    overlaps_chip = true;
                }
            }
        }
        let is_noop = (range_start == range_end && replacement.is_empty())
            || (!overlaps_chip && prev.get(range_start..range_end) == Some(replacement));
        if is_noop {
            self.selection = (
                floor_char_boundary(&prev, new_selection.0.min(prev.len())),
                floor_char_boundary(&prev, new_selection.1.min(prev.len())),
            );
            return (Vec::new(), range_start);
        }
        let is_plain_single_char_insert = record_undo
            && range_start == range_end
            && !replacement.is_empty()
            && replacement.chars().count() == 1
            && !replacement.chars().any(char::is_whitespace);
        if record_undo {
            let coalesce = is_plain_single_char_insert
                && self.last_plain_insert_cursor == Some(range_start)
                && !self.undo_stack.is_empty();
            if !coalesce {
                let mut snap = self.snapshot();
                snap.selection = (
                    floor_char_boundary(&prev, pre_selection.0.min(prev.len())),
                    floor_char_boundary(&prev, pre_selection.1.min(prev.len())),
                );
                self.push_undo_snapshot(snap);
            } else {
                self.redo_stack.clear();
            }
        }
        let mut removed_ids = Vec::new();
        let mut out = Vec::with_capacity(self.parts.len() + 2);
        let mut cursor = 0usize;
        let mut inserted = false;
        let old_parts = std::mem::take(&mut self.parts);
        let old_ranks: Vec<(u64, usize)> = spans.iter().map(|s| (s.id, s.rank)).collect();

        for part in old_parts {
            match part {
                DraftPart::Text(s) => {
                    let end = cursor + s.len();
                    if end <= range_start || cursor >= range_end {
                        if !inserted && cursor == range_start && range_start == range_end {
                            if !replacement.is_empty() {
                                out.push(DraftPart::Text(replacement.to_string()));
                            }
                            inserted = true;
                        }
                        out.push(DraftPart::Text(s));
                    } else {
                        if cursor < range_start {
                            let local = floor_char_boundary(&s, range_start - cursor);
                            if local > 0 {
                                out.push(DraftPart::Text(s[..local].to_string()));
                            }
                        }
                        if !inserted {
                            if !replacement.is_empty() {
                                out.push(DraftPart::Text(replacement.to_string()));
                            }
                            inserted = true;
                        }
                        if end > range_end {
                            let local = floor_char_boundary(&s, range_end - cursor);
                            if local < s.len() {
                                out.push(DraftPart::Text(s[local..].to_string()));
                            }
                        }
                    }
                    cursor = end;
                }
                DraftPart::Chip(id) => {
                    let chip_len = old_ranks
                        .iter()
                        .find(|(cid, _)| *cid == id)
                        .map(|(_, r)| format!("[Image #{r}]").len())
                        .unwrap_or(0);
                    let end = cursor + chip_len;
                    if range_start == range_end && cursor == range_start && !inserted {
                        if !replacement.is_empty() {
                            out.push(DraftPart::Text(replacement.to_string()));
                        }
                        inserted = true;
                        out.push(DraftPart::Chip(id));
                    } else if end <= range_start || cursor >= range_end {
                        out.push(DraftPart::Chip(id));
                    } else {
                        removed_ids.push(id);
                        if !inserted {
                            if !replacement.is_empty() {
                                out.push(DraftPart::Text(replacement.to_string()));
                            }
                            inserted = true;
                        }
                    }
                    cursor = end;
                }
            }
        }
        if !inserted && !replacement.is_empty() {
            out.push(DraftPart::Text(replacement.to_string()));
        }
        self.parts = out;
        let mut removed_paths = Vec::new();
        for rid in removed_ids {
            if let Some(pos) = self.attachments.iter().position(|a| a.id == rid) {
                removed_paths.push(self.attachments.remove(pos).attachment.path);
            }
        }
        self.normalize_parts();
        let next_text = self.serialize_text();
        let chip_expanded =
            range_start != raw_start || range_end != raw_end || !removed_paths.is_empty();
        let next_sel = if chip_expanded {
            let raw_cursor = range_start
                .saturating_add(replacement.len())
                .min(next_text.len());
            let aligned = floor_char_boundary(&next_text, raw_cursor);
            let snapped = snap_offset_for_chip_spans(aligned, &self.chip_spans());
            (snapped, snapped)
        } else {
            (
                floor_char_boundary(&next_text, new_selection.0.min(next_text.len())),
                floor_char_boundary(&next_text, new_selection.1.min(next_text.len())),
            )
        };
        self.selection = next_sel;
        self.last_plain_insert_cursor = if is_plain_single_char_insert && next_sel.0 == next_sel.1 {
            Some(next_sel.1)
        } else {
            None
        };
        self.rev += 1;
        (removed_paths, range_start)
    }

    pub fn replace_range_with_text(
        &mut self,
        start_utf8: usize,
        end_utf8: usize,
        replacement: &str,
    ) -> Vec<PathBuf> {
        let range_start = start_utf8.min(end_utf8);
        let new_cursor = range_start + replacement.len();
        self.apply_edit_range(start_utf8, end_utf8, replacement, (new_cursor, new_cursor))
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.redo_stack.push(current);
        self.parts = prev.parts;
        self.attachments = prev.attachments;
        self.selection = prev.selection;
        self.last_plain_insert_cursor = None;
        self.ime_base_snapshot = None;
        self.ime_marked_range = None;
        self.clear_drag_hover();
        self.rev += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.undo_stack.push(current);
        self.parts = next.parts;
        self.attachments = next.attachments;
        self.selection = next.selection;
        self.last_plain_insert_cursor = None;
        self.ime_base_snapshot = None;
        self.ime_marked_range = None;
        self.clear_drag_hover();
        self.rev += 1;
        true
    }

    pub fn clear(&mut self) {
        self.parts.clear();
        self.attachments.clear();
        self.selection = (0, 0);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ime_base_snapshot = None;
        self.ime_marked_range = None;
        self.last_plain_insert_cursor = None;
        self.clear_drag_hover();
        self.rev += 1;
    }

    pub fn reset_to_plain_text_and_attachments(
        &mut self,
        text: &str,
        attachments: Vec<ComposerAttachment>,
    ) {
        self.parts.clear();
        if !text.is_empty() {
            self.parts.push(DraftPart::Text(text.to_string()));
        }
        self.attachments = attachments
            .into_iter()
            .map(|att| {
                let id = self.next_id;
                self.next_id += 1;
                let numberable = is_numberable_image_mime(&att.media_type);
                TrackedAttachment {
                    id,
                    attachment: att,
                    numberable,
                }
            })
            .collect();
        let len = text.len();
        self.selection = (len, len);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ime_base_snapshot = None;
        self.ime_marked_range = None;
        self.last_plain_insert_cursor = None;
        self.clear_drag_hover();
        self.rev += 1;
    }

    pub fn append_attachments_preserve_chips(
        &mut self,
        added_attachments: Vec<ComposerAttachment>,
        insert_offset_utf8: usize,
    ) -> Vec<u64> {
        let mut unique_attachments = Vec::with_capacity(added_attachments.len());
        let mut seen_paths: Vec<PathBuf> = self
            .attachments
            .iter()
            .map(|existing| existing.attachment.path.clone())
            .collect();
        for att in added_attachments {
            if seen_paths.contains(&att.path) {
                continue;
            }
            seen_paths.push(att.path.clone());
            unique_attachments.push(att);
        }
        if unique_attachments.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let prev_text = self.serialize_text();
        let char_aligned = floor_char_boundary(&prev_text, insert_offset_utf8.min(prev_text.len()));
        let clamped_offset = snap_offset_for_chip_spans(char_aligned, &self.chip_spans());
        let mut inserted_chip_ids = Vec::new();
        for att in unique_attachments {
            let id = self.next_id;
            self.next_id += 1;
            let numberable = is_numberable_image_mime(&att.media_type);
            self.attachments.push(TrackedAttachment {
                id,
                attachment: att,
                numberable,
            });
            if numberable {
                inserted_chip_ids.push(id);
            }
        }
        if !inserted_chip_ids.is_empty() {
            let chip_parts: Vec<DraftPart> = inserted_chip_ids
                .iter()
                .copied()
                .map(DraftPart::Chip)
                .collect();
            let inserted_len: usize = inserted_chip_ids
                .iter()
                .filter_map(|id| self.rank_of(*id))
                .map(|r| format!("[Image #{r}]").len())
                .sum();
            self.insert_parts_at_utf8(clamped_offset, chip_parts);
            let new_cursor = clamped_offset + inserted_len;
            self.selection = (new_cursor, new_cursor);
        }
        self.normalize_parts();
        self.rev += 1;
        inserted_chip_ids
    }

    pub fn reset_to_plain_text_preserving_attachment_count(
        &mut self,
        text: &str,
        cursor_utf8: usize,
    ) {
        self.parts.clear();
        if !text.is_empty() {
            self.parts.push(DraftPart::Text(text.to_string()));
        }
        let clamped = floor_char_boundary(text, cursor_utf8.min(text.len()));
        self.selection = (clamped, clamped);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ime_base_snapshot = None;
        self.ime_marked_range = None;
        self.last_plain_insert_cursor = None;
        self.clear_drag_hover();
        self.rev += 1;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutOs {
    Mac,
    Windows,
}

impl ShortcutOs {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Windows
        }
    }

    pub fn effort_cycle_label(self) -> &'static str {
        match self {
            Self::Mac => "⇧↑",
            Self::Windows => "Shift+↑",
        }
    }

    pub fn format_model_effort_hint(self, model_and_effort: &str, can_cycle: bool) -> String {
        if can_cycle {
            format!("{model_and_effort}  {}", self.effort_cycle_label())
        } else {
            model_and_effort.to_string()
        }
    }
}

pub fn filter_supported_effort_levels(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for canonical in EFFORT_ORDER {
        if raw
            .iter()
            .any(|item| item.trim().eq_ignore_ascii_case(canonical))
        {
            out.push(canonical.to_string());
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortTarget {
    pub scope: String,
    pub account: String,
    pub model: String,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortPending {
    pub target: EffortTarget,
    pub request_id: u64,
    pub old_effort: String,
    pub next_effort: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortKeyInput {
    pub key: String,
    pub shift: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub alt_graph: bool,
    pub repeat: bool,
    pub handled: bool,
    pub composition_signal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortCycleContext {
    pub os: ShortcutOs,
    pub editor_focused: bool,
    pub overlay_open: bool,
    pub ime_composing: bool,
    pub locked: bool,
    pub raw_text_len: usize,
    pub attachment_count: usize,
    pub pending_attachments: usize,
    pub selection_collapsed: bool,
    pub supported_levels: Vec<String>,
    pub current_effort: Option<String>,
    pub target: EffortTarget,
}

impl EffortCycleContext {
    pub fn can_show_hint(&self) -> bool {
        let levels = filter_supported_effort_levels(&self.supported_levels);
        let current_valid = self
            .current_effort
            .as_deref()
            .map(|c| c.trim().to_ascii_lowercase())
            .is_some_and(|c| levels.contains(&c));
        self.editor_focused
            && !self.overlay_open
            && !self.ime_composing
            && !self.locked
            && levels.len() >= 2
            && current_valid
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffortCycleDecision {
    Ignored,
    Cycled {
        next_effort: String,
        request_id: u64,
        target: EffortTarget,
        label: &'static str,
    },
}

#[derive(Debug, Clone, Default)]
pub struct EffortCycleState {
    pub held: bool,
    pub pending: Option<EffortPending>,
    next_request_id: u64,
}

impl EffortCycleState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_ready(&self, ctx: &EffortCycleContext) -> bool {
        let empty = ctx.raw_text_len == 0
            && ctx.attachment_count == 0
            && ctx.pending_attachments == 0
            && ctx.selection_collapsed;
        let levels = filter_supported_effort_levels(&ctx.supported_levels);
        let current_valid = ctx
            .current_effort
            .as_deref()
            .map(|c| c.trim().to_ascii_lowercase())
            .is_some_and(|c| levels.contains(&c));
        ctx.editor_focused
            && !ctx.overlay_open
            && !ctx.ime_composing
            && !ctx.locked
            && empty
            && self.pending.is_none()
            && levels.len() >= 2
            && current_valid
    }

    pub fn on_key_down(
        &mut self,
        ctx: &EffortCycleContext,
        input: &EffortKeyInput,
    ) -> EffortCycleDecision {
        let is_up = matches!(input.key.as_str(), "up" | "ArrowUp");
        let exact =
            is_up && input.shift && !(input.ctrl || input.meta || input.alt || input.alt_graph);
        let blocked = self.held || input.repeat || input.handled || input.composition_signal;
        if !exact || blocked || !self.is_ready(ctx) {
            return EffortCycleDecision::Ignored;
        }
        let levels = filter_supported_effort_levels(&ctx.supported_levels);
        let current = ctx
            .current_effort
            .as_deref()
            .map(|c| c.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let Some(pos) = levels.iter().position(|item| item == &current) else {
            return EffortCycleDecision::Ignored;
        };
        let next_effort = levels[(pos + 1) % levels.len()].clone();
        self.held = true;
        self.next_request_id += 1;
        let request_id = self.next_request_id;
        EffortCycleDecision::Cycled {
            next_effort,
            request_id,
            target: ctx.target.clone(),
            label: ctx.os.effort_cycle_label(),
        }
    }

    pub fn on_key_up(&mut self, key: &str) {
        if matches!(key, "up" | "ArrowUp") {
            self.held = false;
        }
    }

    pub fn on_blur(&mut self) {
        self.held = false;
    }

    pub fn begin_pending(
        &mut self,
        target: EffortTarget,
        request_id: u64,
        old_effort: String,
        next_effort: String,
    ) {
        self.pending = Some(EffortPending {
            target,
            request_id,
            old_effort,
            next_effort,
        });
    }

    pub fn apply_response(
        &mut self,
        target: &EffortTarget,
        request_id: u64,
        ok: bool,
    ) -> Option<String> {
        let pending = self.pending.as_ref()?;
        if pending.target != *target || pending.request_id != request_id {
            return None;
        }
        let resolved = self.pending.take()?;
        if ok {
            Some(resolved.next_effort)
        } else {
            Some(resolved.old_effort)
        }
    }

    pub fn invalidate_on_target_change(&mut self, next_target: &EffortTarget) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.target != *next_target)
        {
            self.pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composer::ComposerAttachmentKind;

    fn img_att(name: &str, size_bytes: u64, mime: &str) -> ComposerAttachment {
        ComposerAttachment {
            path: PathBuf::from(format!("/tmp/composer-ux-test/{name}")),
            name: name.to_string(),
            size_bytes,
            kind: ComposerAttachmentKind::Image,
            media_type: mime.to_string(),
        }
    }

    fn file_att(name: &str, size_bytes: u64, mime: &str) -> ComposerAttachment {
        ComposerAttachment {
            path: PathBuf::from(format!("/tmp/composer-ux-test/{name}")),
            name: name.to_string(),
            size_bytes,
            kind: ComposerAttachmentKind::File,
            media_type: mime.to_string(),
        }
    }

    fn base_ctx(os: ShortcutOs) -> EffortCycleContext {
        EffortCycleContext {
            os,
            editor_focused: true,
            overlay_open: false,
            ime_composing: false,
            locked: false,
            raw_text_len: 0,
            attachment_count: 0,
            pending_attachments: 0,
            selection_collapsed: true,
            supported_levels: vec!["low".into(), "medium".into(), "high".into()],
            current_effort: Some("low".into()),
            target: EffortTarget {
                scope: "session:s1".into(),
                account: "acc:a".into(),
                model: "m-1".into(),
                generation: 1,
            },
        }
    }

    fn shift_up() -> EffortKeyInput {
        EffortKeyInput {
            key: "ArrowUp".into(),
            shift: true,
            ctrl: false,
            meta: false,
            alt: false,
            alt_graph: false,
            repeat: false,
            handled: false,
            composition_signal: false,
        }
    }

    #[test]
    fn a1_a2_a3_insert_at_position_mid_delete_renumber_and_reinsert() {
        let mut state = ComposerInlineState::new();
        state.apply_edit_range(0, 0, "왼쪽오른쪽", ("왼쪽오른쪽".len(), "왼쪽오른쪽".len()));
        let left_len = "왼쪽".len();

        let drop1 = state.drop_attachments_at(
            left_len,
            vec![
                img_att("A.png", 100, "image/png"),
                img_att("B.jpg", 120, "image/jpeg"),
                img_att("C.webp", 140, "image/webp"),
            ],
            false,
        );
        assert_eq!(drop1.added_count, 3);
        assert_eq!(drop1.rejected_count, 0);
        assert_eq!(
            state.serialize_text(),
            "왼쪽[Image #1][Image #2][Image #3]오른쪽"
        );
        assert_eq!(state.image_numbers(), vec![Some(1), Some(2), Some(3)]);

        let id_b = state.attachments()[1].id;
        let removed = state.remove_by_id(id_b).unwrap();
        assert_eq!(removed.removed_number, Some(2));
        assert_eq!(removed.remaining_images, 2);
        assert_eq!(state.serialize_text(), "왼쪽[Image #1][Image #2]오른쪽");
        assert_eq!(state.image_numbers(), vec![Some(1), Some(2)]);

        let drop2 =
            state.drop_attachments_at(left_len, vec![img_att("D.gif", 80, "image/gif")], false);
        assert_eq!(drop2.added_count, 1);
        assert_eq!(
            state.serialize_text(),
            "왼쪽[Image #3][Image #1][Image #2]오른쪽"
        );
        let (wire_text, wire_atts) = state.serialize_wire_payload();
        assert_eq!(wire_text, "왼쪽[Image #3][Image #1][Image #2]오른쪽");
        let names: Vec<&str> = wire_atts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["A.png", "C.webp", "D.gif"]);

        assert!(state.undo());
        assert_eq!(state.serialize_text(), "왼쪽[Image #1][Image #2]오른쪽");
        assert_eq!(state.attachments().len(), 2);
        assert!(state.redo());
        assert_eq!(
            state.serialize_text(),
            "왼쪽[Image #3][Image #1][Image #2]오른쪽"
        );
        assert_eq!(state.attachments().len(), 3);
    }

    #[test]
    fn a1_a4_enforces_4_limit_byte_caps_partial_accept_and_unnumbered_files() {
        let mut state = ComposerInlineState::new();
        let d1 = state.drop_attachments_at(
            0,
            vec![
                img_att("a.png", 4 * 1024 * 1024, "image/png"),
                file_att("notes.txt", 256, "text/plain"),
                img_att("scan.heic", 512, "image/heic"),
                img_att("b.png", 4 * 1024 * 1024, "image/png"),
                img_att("c.png", 100, "image/png"),
            ],
            false,
        );
        assert_eq!(state.attachments().len(), 4);
        assert_eq!(d1.rejected_count, 1);
        assert_eq!(state.image_numbers(), vec![Some(1), None, None, Some(2)]);
        assert_eq!(state.serialize_text(), "[Image #1][Image #2]");

        let mut total_state = ComposerInlineState::new();
        let d_total = total_state.drop_attachments_at(
            0,
            vec![
                img_att("p1.png", 8 * 1024 * 1024, "image/png"),
                img_att("p2.png", 4 * 1024 * 1024 + 1, "image/png"),
                img_att("p3.png", 4 * 1024 * 1024, "image/png"),
            ],
            false,
        );
        assert_eq!(total_state.attachments().len(), 2);
        assert_eq!(d_total.rejected_count, 1);
        assert_eq!(total_state.serialize_text(), "[Image #1][Image #2]");

        let mut ime_state = ComposerInlineState::new();
        let d_ime = ime_state.drop_attachments_at(0, vec![img_att("x.png", 10, "image/png")], true);
        assert_eq!(d_ime.added_count, 0);
        assert_eq!(d_ime.errors, vec![IME_DROP_REJECTED_NOTICE_KO.to_string()]);
    }

    #[test]
    fn a2_a5_manual_typed_marker_is_unlinked_and_undo_clears_redo_on_new_edit() {
        let mut state = ComposerInlineState::new();
        state.drop_attachments_at(
            0,
            vec![
                img_att("A.png", 10, "image/png"),
                img_att("B.png", 20, "image/png"),
            ],
            false,
        );
        assert_eq!(state.chip_spans().len(), 2);

        let prev_len = state.serialize_text().len();
        state.apply_edit_range(
            prev_len,
            prev_len,
            " [Image #1]",
            (
                prev_len + " [Image #1]".len(),
                prev_len + " [Image #1]".len(),
            ),
        );
        assert_eq!(state.chip_spans().len(), 2);
        assert_eq!(state.serialize_text(), "[Image #1][Image #2] [Image #1]");

        let id_a = state.attachments()[0].id;
        state.remove_by_id(id_a);
        assert_eq!(state.attachments().len(), 1);
        assert_eq!(state.chip_spans().len(), 1);
        assert_eq!(state.serialize_text(), "[Image #1] [Image #1]");
        assert_eq!(state.chip_spans()[0].start, 0);

        assert!(state.undo());
        assert_eq!(state.attachments().len(), 2);
        assert_eq!(state.serialize_text(), "[Image #1][Image #2] [Image #1]");
        let end_pos = state.serialize_text().len();
        state.apply_edit_range(end_pos, end_pos, "!", (end_pos + 1, end_pos + 1));
        assert!(!state.can_redo());

        let chip_end = state.chip_spans()[0].end;
        let removed_paths = state.replace_range_with_text(chip_end - 2, chip_end - 1, "");
        assert_eq!(
            removed_paths,
            vec![PathBuf::from("/tmp/composer-ux-test/A.png")]
        );
        assert_eq!(state.attachments().len(), 1);
        assert_eq!(state.chip_spans().len(), 1);
    }

    #[test]
    fn hit_test_layout_segments_handles_chip_halves_lines_and_multibyte() {
        let segs = vec![
            LayoutSegment {
                utf8_start: 0,
                utf8_end: "가".len(),
                x: 10.0,
                width: 20.0,
                line_index: 0,
                kind: LayoutRunKind::Text { text: "가".into() },
            },
            LayoutSegment {
                utf8_start: "가".len(),
                utf8_end: "가".len() + "[Image #1]".len(),
                x: 30.0,
                width: 80.0,
                line_index: 0,
                kind: LayoutRunKind::Chip {
                    id: 1,
                    display_len: "[Image #1]".len(),
                },
            },
            LayoutSegment {
                utf8_start: "가".len() + "[Image #1]".len(),
                utf8_end: "가".len() + "[Image #1]".len() + "나".len(),
                x: 110.0,
                width: 20.0,
                line_index: 0,
                kind: LayoutRunKind::Text { text: "나".into() },
            },
            LayoutSegment {
                utf8_start: "가".len() + "[Image #1]".len() + "나".len(),
                utf8_end: "가".len() + "[Image #1]".len() + "나".len() + "다".len(),
                x: 10.0,
                width: 20.0,
                line_index: 1,
                kind: LayoutRunKind::Text { text: "다".into() },
            },
        ];
        let chip_start = "가".len();
        let chip_end = chip_start + "[Image #1]".len();

        let before = hit_test_layout_segments(&segs, 24.0, 10.0, 100.0, 49.0, 110.0);
        assert_eq!(before.utf8_offset, chip_start);
        assert_eq!(before.boundary_x, 30.0);

        let after = hit_test_layout_segments(&segs, 24.0, 10.0, 100.0, 89.0, 110.0);
        assert_eq!(after.utf8_offset, chip_end);
        assert_eq!(after.boundary_x, 110.0);

        let above = hit_test_layout_segments(&segs, 24.0, 10.0, 100.0, 5.0, 50.0);
        assert_eq!(above.utf8_offset, 0);

        let line2_end = hit_test_layout_segments(&segs, 24.0, 10.0, 100.0, 300.0, 130.0);
        assert_eq!(line2_end.utf8_offset, chip_end + "나".len() + "다".len());

        let mut state = ComposerInlineState::new();
        state.set_drag_hover(Some(chip_start), Some(RectF::new(29.0, 102.0, 2.0, 20.0)));
        assert!(state.drag_indicator().is_some());
        state.clear_drag_hover();
        assert!(state.drag_hover_utf8().is_none());
        assert!(state.drag_indicator().is_none());
    }

    #[test]
    fn k1_k2_k3_k4_k5_effort_shortcut_mac_and_windows() {
        for os in [ShortcutOs::Mac, ShortcutOs::Windows] {
            let mut st = EffortCycleState::new();
            let mut ctx = base_ctx(os);
            let expected_label = match os {
                ShortcutOs::Mac => "⇧↑",
                ShortcutOs::Windows => "Shift+↑",
            };
            assert_eq!(os.effort_cycle_label(), expected_label);

            match st.on_key_down(&ctx, &shift_up()) {
                EffortCycleDecision::Cycled {
                    next_effort,
                    label,
                    request_id,
                    target,
                } => {
                    assert_eq!(next_effort, "medium");
                    assert_eq!(label, expected_label);
                    st.begin_pending(target.clone(), request_id, "low".into(), next_effort);
                    assert_eq!(
                        st.apply_response(&target, request_id, true),
                        Some("medium".into())
                    );
                }
                EffortCycleDecision::Ignored => panic!("expected cycle for {os:?}"),
            }

            let mut repeat_key = shift_up();
            repeat_key.repeat = true;
            assert_eq!(
                st.on_key_down(&ctx, &repeat_key),
                EffortCycleDecision::Ignored
            );
            assert_eq!(
                st.on_key_down(&ctx, &shift_up()),
                EffortCycleDecision::Ignored
            );

            st.on_key_up("ArrowUp");
            ctx.current_effort = Some("high".into());
            match st.on_key_down(&ctx, &shift_up()) {
                EffortCycleDecision::Cycled { next_effort, .. } => {
                    assert_eq!(next_effort, "low");
                }
                EffortCycleDecision::Ignored => panic!("expected wrap-around"),
            }
            st.on_blur();

            let mut non_empty = ctx.clone();
            non_empty.raw_text_len = 1;
            assert_eq!(
                st.on_key_down(&non_empty, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut ws_only = ctx.clone();
            ws_only.raw_text_len = " ".len();
            assert_eq!(
                st.on_key_down(&ws_only, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut nl_only = ctx.clone();
            nl_only.raw_text_len = "\n".len();
            assert_eq!(
                st.on_key_down(&nl_only, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut non_collapsed = ctx.clone();
            non_collapsed.selection_collapsed = false;
            assert_eq!(
                st.on_key_down(&non_collapsed, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut pending_att = ctx.clone();
            pending_att.pending_attachments = 1;
            assert_eq!(
                st.on_key_down(&pending_att, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut attached = ctx.clone();
            attached.attachment_count = 1;
            assert_eq!(
                st.on_key_down(&attached, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut ime = ctx.clone();
            ime.ime_composing = true;
            assert_eq!(
                st.on_key_down(&ime, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut overlay = ctx.clone();
            overlay.overlay_open = true;
            assert_eq!(
                st.on_key_down(&overlay, &shift_up()),
                EffortCycleDecision::Ignored
            );

            let mut single = ctx.clone();
            single.supported_levels = vec!["medium".into()];
            single.current_effort = Some("medium".into());
            assert_eq!(
                st.on_key_down(&single, &shift_up()),
                EffortCycleDecision::Ignored
            );
            assert!(!single.can_show_hint());

            let mut with_ctrl = shift_up();
            with_ctrl.ctrl = true;
            assert_eq!(
                st.on_key_down(&ctx, &with_ctrl),
                EffortCycleDecision::Ignored
            );

            let mut with_meta = shift_up();
            with_meta.meta = true;
            assert_eq!(
                st.on_key_down(&ctx, &with_meta),
                EffortCycleDecision::Ignored
            );

            let mut with_alt = shift_up();
            with_alt.alt = true;
            assert_eq!(
                st.on_key_down(&ctx, &with_alt),
                EffortCycleDecision::Ignored
            );

            let mut with_alt_graph = shift_up();
            with_alt_graph.alt_graph = true;
            assert_eq!(
                st.on_key_down(&ctx, &with_alt_graph),
                EffortCycleDecision::Ignored
            );

            let mut comp_sig = shift_up();
            comp_sig.composition_signal = true;
            assert_eq!(
                st.on_key_down(&ctx, &comp_sig),
                EffortCycleDecision::Ignored
            );

            let old_target = ctx.target.clone();
            st.begin_pending(old_target.clone(), 99, "high".into(), "low".into());
            let mut new_target = old_target.clone();
            new_target.generation = 2;
            st.invalidate_on_target_change(&new_target);
            assert_eq!(st.apply_response(&old_target, 99, true), None);
        }
    }

    #[test]
    fn layout_geometry_tray_badges_remove_and_chips_have_zero_overlap() {
        let empty = compute_attachment_tray_geometry(16.0, 20.0, &[]);
        assert_eq!(empty.tray.h, 0.0);
        assert_eq!(empty.gap_to_body, 0.0);
        assert_eq!(empty.body_top, 20.0);

        let full = compute_attachment_tray_geometry(16.0, 20.0, &[Some(1), None, Some(2), Some(3)]);
        assert_eq!(full.tray.h, 48.0);
        assert_eq!(full.gap_to_body, 12.0);
        assert_eq!(full.body_top, 80.0);
        assert_eq!(full.required_width, 600.0);

        for (i, card) in full.cards.iter().enumerate() {
            assert_eq!(card.card.h, 48.0);
            assert_eq!(card.card.w, 144.0);
            assert_eq!(card.thumb.intersection_area(card.name), 0.0);
            assert_eq!(card.thumb.intersection_area(card.remove_btn), 0.0);
            assert_eq!(card.name.intersection_area(card.remove_btn), 0.0);
            if let Some(badge) = card.badge {
                assert_eq!(badge.w, 24.0);
                assert_eq!(badge.h, 20.0);
                assert_eq!(badge.intersection_area(card.thumb), 0.0);
                assert_eq!(badge.intersection_area(card.name), 0.0);
                assert_eq!(badge.intersection_area(card.remove_btn), 0.0);
            }
            if i + 1 < full.cards.len() {
                assert_eq!(card.card.intersection_area(full.cards[i + 1].card), 0.0);
            }
        }

        let chip = compute_inline_chip_rect(40.0, 100.0, 25.0, 62.3);
        assert_eq!(chip.h, 20.0);
        assert_eq!(chip.w, 75.0);
        assert!((chip.y - 102.5).abs() < 0.01);

        let indicator = compute_drop_indicator_rect(10.0, 100.0, 25.0, 10.0, 200.0);
        assert_eq!(indicator.w, 2.0);
        assert_eq!(indicator.h, 20.0);
        assert_eq!(indicator.x, 10.0);
    }

    #[test]
    fn r2_apply_edit_range_counterexamples_preserve_and_renumber_chips() {
        let mut s1 = ComposerInlineState::new();
        s1.drop_attachments_at(0, vec![img_att("A.png", 10, "image/png")], false);
        assert_eq!(s1.serialize_text(), "[Image #1]");
        let removed = s1.apply_edit_range(0, 0, "[", (1, 1));
        assert!(removed.is_empty());
        assert_eq!(s1.serialize_text(), "[[Image #1]");
        assert_eq!(s1.attachments().len(), 1);
        assert_eq!(s1.chip_spans().len(), 1);
        assert_eq!(s1.chip_spans()[0].start, 1);
        assert_eq!(s1.chip_spans()[0].end, 11);

        let mut s2 = ComposerInlineState::new();
        s2.drop_attachments_at(
            0,
            vec![
                img_att("A.png", 10, "image/png"),
                img_att("B.png", 20, "image/png"),
            ],
            false,
        );
        assert_eq!(s2.serialize_text(), "[Image #1][Image #2]");
        let removed2 = s2.apply_edit_range(0, 10, "", (0, 0));
        assert_eq!(removed2, vec![PathBuf::from("/tmp/composer-ux-test/A.png")]);
        assert_eq!(s2.serialize_text(), "[Image #1]");
        assert_eq!(s2.attachments().len(), 1);
        assert_eq!(s2.attachments()[0].attachment.name, "B.png");
        assert_eq!(s2.chip_spans().len(), 1);
        assert_eq!(s2.chip_spans()[0].rank, 1);

        let removed3 = s1.apply_edit_range(0, 1, "", (0, 0));
        assert!(removed3.is_empty());
        assert_eq!(s1.serialize_text(), "[Image #1]");
        assert_eq!(s1.attachments().len(), 1);
        assert_eq!(s1.chip_spans().len(), 1);
        assert_eq!(s1.chip_spans()[0].start, 0);
        assert_eq!(s1.chip_spans()[0].end, 10);
    }

    #[test]
    fn r2_drop_attachments_aligns_multibyte_utf8_offset() {
        let mut state = ComposerInlineState::new();
        let seed = "가나다🚀라";
        state.apply_edit_range(0, 0, seed, (seed.len(), seed.len()));
        let mid_korean = 1;
        let out =
            state.drop_attachments_at(mid_korean, vec![img_att("k.png", 10, "image/png")], false);
        assert_eq!(out.added_count, 1);
        assert_eq!(state.serialize_text(), "[Image #1]가나다🚀라");
        assert_eq!(out.new_cursor_utf8, "[Image #1]".len());
        assert_eq!(
            state.selection(),
            (out.new_cursor_utf8, out.new_cursor_utf8)
        );

        let mid_emoji = state.serialize_text().find('🚀').unwrap() + 2;
        let expected_insert = state.serialize_text().find('🚀').unwrap();
        let out2 =
            state.drop_attachments_at(mid_emoji, vec![img_att("e.png", 10, "image/png")], false);
        assert_eq!(out2.added_count, 1);
        assert_eq!(out2.new_cursor_utf8, expected_insert + "[Image #2]".len());
        assert!(
            state
                .serialize_text()
                .is_char_boundary(out2.new_cursor_utf8)
        );
        assert_eq!(
            state.selection(),
            (out2.new_cursor_utf8, out2.new_cursor_utf8)
        );
    }

    #[test]
    fn r2_undo_redo_selection_coalescing_and_stack_cap() {
        let mut state = ComposerInlineState::new();
        state.apply_edit_range(0, 0, "abcdef", (6, 6));
        state.set_selection(2, 5);
        state.apply_edit_range(2, 5, "X", (3, 3));
        assert_eq!(state.serialize_text(), "abXf");
        assert_eq!(state.selection(), (3, 3));
        assert!(state.undo());
        assert_eq!(state.serialize_text(), "abcdef");
        assert_eq!(state.selection(), (2, 5));
        assert!(state.redo());
        assert_eq!(state.serialize_text(), "abXf");
        assert_eq!(state.selection(), (3, 3));

        let mut typed = ComposerInlineState::new();
        for (i, ch) in "abcdefghijklmnopqrst".chars().enumerate() {
            let s = ch.to_string();
            typed.apply_edit_range(i, i, &s, (i + 1, i + 1));
        }
        assert_eq!(typed.serialize_text(), "abcdefghijklmnopqrst");
        assert_eq!(typed.undo_len(), 1);
        assert!(typed.undo());
        assert_eq!(typed.serialize_text(), "");

        let mut capped = ComposerInlineState::new();
        for i in 0..150 {
            let pos = capped.serialize_text().len();
            let s = format!(" {i}");
            capped.apply_edit_range(pos, pos, &s, (pos + s.len(), pos + s.len()));
        }
        assert_eq!(capped.undo_len(), MAX_UNDO_STACK);
    }

    #[test]
    fn r2_mime_count_rejected_drop_indicator_tokens_and_clipboard_append() {
        assert!(is_numberable_image_mime("image/png"));
        assert!(is_numberable_image_mime("image/png; charset=binary"));
        assert!(is_numberable_image_mime("IMAGE/WEBP; name=test.webp"));
        assert!(is_numberable_image_mime("image/jpeg"));
        assert!(is_numberable_image_mime("image/gif"));
        assert!(!is_numberable_image_mime("image/jpg"));
        assert!(!is_numberable_image_mime("image/heic"));

        let mut state = ComposerInlineState::new();
        let d = state.drop_attachments_at(
            0,
            vec![
                img_att("1.png", 10, "image/png"),
                img_att("empty.png", 0, "image/png"),
                img_att("2.png", 10, "image/png"),
                img_att("3.png", 10, "image/png"),
                img_att("4.png", 10, "image/png"),
                img_att("5.png", 10, "image/png"),
            ],
            false,
        );
        assert_eq!(d.added_count, 4);
        assert_eq!(d.rejected_count, 2);
        assert!(
            d.errors
                .iter()
                .any(|e| e == "파일은 4개까지 붙일 수 있어요. 1개는 붙이지 못했어요."),
            "unexpected errors: {:?}",
            d.errors
        );

        let before =
            compute_drop_indicator_rect_outside(40.0, 100.0, 25.0, 0.0, 200.0, false, true);
        assert_eq!(before.x, 38.0);
        assert_eq!(before.right(), 40.0);
        let after =
            compute_drop_indicator_rect_outside(100.0, 100.0, 25.0, 0.0, 200.0, true, false);
        assert_eq!(after.x, 100.0);
        assert_eq!(after.right(), 102.0);
        assert_eq!(ATTACHMENT_INFO_X_PX, 52.0);
        assert_eq!(ATTACHMENT_NAME_Y_PX, 26.0);
        assert_eq!(ATTACHMENT_NAME_HEIGHT_PX, 18.0);
        assert_eq!(ATTACHMENT_REMOVE_X_PX, 98.0);

        let mut clip = ComposerInlineState::new();
        clip.drop_attachments_at(0, vec![img_att("drop.png", 10, "image/png")], false);
        let ids = clip.append_attachments_preserve_chips(
            vec![img_att("paste.png", 20, "image/png")],
            clip.serialize_text().len(),
        );
        assert_eq!(ids.len(), 1);
        assert_eq!(clip.serialize_text(), "[Image #1][Image #2]");
        assert_eq!(clip.image_numbers(), vec![Some(1), Some(2)]);
        assert_eq!(clip.chip_spans().len(), 2);

        let spans = clip.chip_spans();
        assert_eq!(
            snap_offset_for_chip_spans(spans[0].start + 2, &spans),
            spans[0].start
        );
        assert_eq!(
            snap_offset_for_chip_spans(spans[0].end - 1, &spans),
            spans[0].end
        );

        let mut st = EffortCycleState::new();
        let ctx = base_ctx(ShortcutOs::Mac);
        let EffortCycleDecision::Cycled {
            next_effort,
            request_id,
            target,
            ..
        } = st.on_key_down(&ctx, &shift_up())
        else {
            panic!("expected cycle");
        };
        st.begin_pending(target.clone(), request_id, "low".into(), next_effort);
        assert_eq!(
            st.apply_response(&target, request_id, false),
            Some("low".into())
        );
        assert!(st.pending.is_none());
    }

    #[test]
    fn r3_b1_chip_expanded_backspace_moves_cursor_to_expansion_start() {
        let mut two = ComposerInlineState::new();
        two.drop_attachments_at(
            0,
            vec![
                img_att("A.png", 10, "image/png"),
                img_att("B.png", 20, "image/png"),
            ],
            false,
        );
        let end = two.serialize_text().len();
        two.apply_edit_range(end, end, "abc", (end + 3, end + 3));
        assert_eq!(two.serialize_text(), "[Image #1][Image #2]abc");
        two.set_selection(10, 10);
        let removed = two.apply_edit_range(9, 10, "", (9, 9));
        assert_eq!(removed, vec![PathBuf::from("/tmp/composer-ux-test/A.png")]);
        assert_eq!(two.serialize_text(), "[Image #1]abc");
        assert_eq!(two.selection(), (0, 0));
        two.apply_edit_range(0, 0, "x", (1, 1));
        assert_eq!(two.serialize_text(), "x[Image #1]abc");
        assert_eq!(two.attachments().len(), 1);
        assert_eq!(two.attachments()[0].attachment.name, "B.png");
        assert_eq!(two.chip_spans().len(), 1);
        assert_eq!(two.chip_spans()[0].start, 1);
        assert_eq!(two.chip_spans()[0].end, 11);

        let mut one = ComposerInlineState::new();
        one.drop_attachments_at(0, vec![img_att("A.png", 10, "image/png")], false);
        let end1 = one.serialize_text().len();
        one.apply_edit_range(end1, end1, "hello world", (end1 + 11, end1 + 11));
        assert_eq!(one.serialize_text(), "[Image #1]hello world");
        one.set_selection(10, 10);
        let removed1 = one.apply_edit_range(9, 10, "", (9, 9));
        assert_eq!(removed1, vec![PathBuf::from("/tmp/composer-ux-test/A.png")]);
        assert_eq!(one.serialize_text(), "hello world");
        assert_eq!(one.selection(), (0, 0));
    }

    #[test]
    fn r3_m1_ime_preedit_batches_undo_and_syncs_overlapping_chip() {
        let mut s = ComposerInlineState::new();
        s.apply_ime_edit_range(0, 0, "ㅎ", (0, 0), (3, 3), false, true);
        assert_eq!(s.undo_len(), 0);
        s.apply_ime_edit_range(0, 3, "하", (3, 3), (3, 3), true, true);
        assert_eq!(s.undo_len(), 0);
        s.apply_ime_edit_range(0, 3, "한", (3, 3), (3, 3), true, true);
        assert_eq!(s.undo_len(), 0);
        s.apply_ime_edit_range(0, 3, "한", (3, 3), (3, 3), true, false);
        assert_eq!(s.serialize_text(), "한");
        assert_eq!(s.undo_len(), 1);
        assert!(s.undo());
        assert_eq!(s.serialize_text(), "");
        assert_eq!(s.selection(), (0, 0));

        let mut via_unmark = ComposerInlineState::new();
        via_unmark.apply_ime_edit_range(0, 0, "ㅎ", (0, 0), (3, 3), false, true);
        via_unmark.apply_ime_edit_range(0, 3, "하", (3, 3), (3, 3), true, true);
        via_unmark.apply_ime_edit_range(0, 3, "한", (3, 3), (3, 3), true, true);
        assert_eq!(via_unmark.undo_len(), 0);
        assert!(via_unmark.finish_composition((3, 3)));
        assert_eq!(via_unmark.undo_len(), 1);
        assert_eq!(via_unmark.selection(), (3, 3));

        let mut noop = ComposerInlineState::new();
        noop.apply_ime_edit_range(0, 0, "ㅎ", (0, 0), (3, 3), false, true);
        noop.apply_ime_edit_range(0, 3, "", (3, 3), (0, 0), true, false);
        assert_eq!(noop.serialize_text(), "");
        assert_eq!(noop.undo_len(), 0);

        let mut chip = ComposerInlineState::new();
        chip.drop_attachments_at(
            0,
            vec![
                img_att("A.png", 10, "image/png"),
                img_att("B.png", 20, "image/png"),
            ],
            false,
        );
        let base_undo = chip.undo_len();
        chip.set_selection(5, 10);
        let removed = chip.apply_ime_edit_range(5, 10, "ㅎ", (5, 10), (8, 8), false, true);
        assert_eq!(removed, vec![PathBuf::from("/tmp/composer-ux-test/A.png")]);
        assert_eq!(chip.serialize_text(), "ㅎ[Image #1]");
        assert_eq!(chip.undo_len(), base_undo);
        let r2 = chip.apply_ime_edit_range(5, 8, "하", (8, 8), (8, 8), true, true);
        assert!(r2.is_empty());
        assert_eq!(chip.serialize_text(), "하[Image #1]");
        assert_eq!(chip.selection(), (3, 3));
        assert_eq!(chip.attachments().len(), 1);
        assert_eq!(chip.undo_len(), base_undo);
        assert!(chip.finish_composition((8, 8)));
        assert_eq!(chip.serialize_text(), "하[Image #1]");
        assert_eq!(chip.selection(), (3, 3));
        assert_eq!(chip.undo_len(), base_undo + 1);
        assert!(chip.undo());
        assert_eq!(chip.serialize_text(), "[Image #1][Image #2]");
        assert_eq!(chip.attachments().len(), 2);
    }

    #[test]
    fn r3_m2_reset_plain_text_clears_undo_and_redo() {
        let mut s = ComposerInlineState::new();
        s.apply_edit_range(0, 0, "first", (5, 5));
        s.apply_edit_range(5, 5, " second", (12, 12));
        assert!(s.undo());
        assert!(s.can_undo());
        assert!(s.can_redo());
        s.reset_to_plain_text_preserving_attachment_count("queued", 6);
        assert!(!s.can_undo());
        assert!(!s.can_redo());
        assert_eq!(s.undo_len(), 0);
        assert_eq!(s.serialize_text(), "queued");
        assert_eq!(s.selection(), (6, 6));
    }

    #[test]
    fn r3_m3_undo_restores_exact_pre_edit_caret_and_reverse_selection() {
        let mut collapsed = ComposerInlineState::new();
        collapsed.apply_edit_range(0, 0, "abcdef", (6, 6));
        collapsed.set_selection(5, 5);
        collapsed.apply_edit_range_with_pre_selection(4, 5, "", (5, 5), (4, 4));
        assert_eq!(collapsed.serialize_text(), "abcdf");
        assert!(collapsed.undo());
        assert_eq!(collapsed.serialize_text(), "abcdef");
        assert_eq!(collapsed.selection(), (5, 5));

        let mut rev = ComposerInlineState::new();
        rev.apply_edit_range(0, 0, "abcdef", (6, 6));
        rev.set_selection(5, 2);
        rev.apply_edit_range_with_pre_selection(2, 5, "X", (5, 2), (3, 3));
        assert_eq!(rev.serialize_text(), "abXf");
        assert!(rev.undo());
        assert_eq!(rev.serialize_text(), "abcdef");
        assert_eq!(rev.selection(), (5, 2));
    }

    #[test]
    fn r3_m4_effort_invalidation_on_account_and_reset() {
        let mut st = EffortCycleState::new();
        let ctx = base_ctx(ShortcutOs::Mac);
        let EffortCycleDecision::Cycled {
            next_effort,
            request_id,
            target,
            ..
        } = st.on_key_down(&ctx, &shift_up())
        else {
            panic!("expected cycle");
        };
        st.begin_pending(target.clone(), request_id, "low".into(), next_effort);
        let mut account_target = target.clone();
        account_target.account = "acc:b".into();
        account_target.generation += 1;
        st.invalidate_on_target_change(&account_target);
        assert!(st.pending.is_none());
        assert_eq!(st.apply_response(&target, request_id, false), None);

        st.on_key_up("ArrowUp");
        let mut ctx2 = ctx.clone();
        ctx2.target = account_target;
        let EffortCycleDecision::Cycled {
            next_effort: next2,
            request_id: req2,
            target: target2,
            ..
        } = st.on_key_down(&ctx2, &shift_up())
        else {
            panic!("expected cycle");
        };
        st.begin_pending(target2.clone(), req2, "low".into(), next2);
        let mut reset_target = target2.clone();
        reset_target.model = String::new();
        reset_target.generation += 1;
        st.invalidate_on_target_change(&reset_target);
        assert!(st.pending.is_none());
        assert_eq!(st.apply_response(&target2, req2, true), None);
    }

    #[test]
    fn r3_m3_drop_indicator_zero_overlap_at_min_x() {
        let min_x = 16.0;
        let max_x = 240.0;
        let line_y = 100.0;
        let line_height = 25.0;
        let (chip_x, chip_w) = inset_chip_horizontal_span(min_x, min_x + 80.0, min_x);
        let chip_rect = RectF::new(
            chip_x,
            line_y + (line_height - INLINE_CHIP_HEIGHT_PX) / 2.0,
            chip_w,
            INLINE_CHIP_HEIGHT_PX,
        );
        let indicator = compute_drop_indicator_rect_outside(
            min_x,
            line_y,
            line_height,
            min_x,
            max_x,
            false,
            true,
        );
        assert_eq!(indicator.intersection_area(chip_rect), 0.0);

        let indicator_center =
            compute_drop_indicator_rect(min_x, line_y, line_height, min_x, max_x);
        assert_eq!(indicator_center.intersection_area(chip_rect), 0.0);

        let (chip1_x, chip1_w) = inset_chip_horizontal_span(min_x, min_x + 80.0, min_x);
        let (chip2_x, chip2_w) = inset_chip_horizontal_span(min_x + 80.0, min_x + 160.0, min_x);
        let chip1 = RectF::new(chip1_x, chip_rect.y, chip1_w, INLINE_CHIP_HEIGHT_PX);
        let chip2 = RectF::new(chip2_x, chip_rect.y, chip2_w, INLINE_CHIP_HEIGHT_PX);
        let between = compute_drop_indicator_rect_outside(
            min_x + 80.0,
            line_y,
            line_height,
            min_x,
            max_x,
            true,
            true,
        );
        assert_eq!(between.intersection_area(chip1), 0.0);
        assert_eq!(between.intersection_area(chip2), 0.0);

        let (padded_x, padded_w) =
            inset_chip_horizontal_span(min_x + 1.0, min_x + 81.0, min_x + 1.0);
        let padded_chip = RectF::new(padded_x, chip_rect.y, padded_w, INLINE_CHIP_HEIGHT_PX);
        let padded_indicator = compute_drop_indicator_rect_outside(
            min_x + 1.0,
            line_y,
            line_height,
            min_x,
            max_x,
            false,
            true,
        );
        assert_eq!(padded_indicator.intersection_area(padded_chip), 0.0);
    }

    #[test]
    fn r3_ime_direct_commit_and_empty_cancel_after_chip_overlap() {
        let mut commit_8 = ComposerInlineState::new();
        commit_8.drop_attachments_at(0, vec![img_att("A.png", 10, "image/png")], false);
        commit_8.apply_edit_range(10, 10, "hello world", (21, 21));
        assert_eq!(commit_8.serialize_text(), "[Image #1]hello world");
        let base_undo = commit_8.undo_len();
        commit_8.set_selection(5, 10);
        let removed = commit_8.apply_ime_edit_range(5, 10, "ㅎ", (5, 10), (8, 8), false, true);
        assert_eq!(removed, vec![PathBuf::from("/tmp/composer-ux-test/A.png")]);
        assert_eq!(commit_8.serialize_text(), "ㅎhello world");
        commit_8.apply_ime_edit_range(5, 8, "한", (8, 8), (8, 8), true, false);
        assert_eq!(commit_8.serialize_text(), "한hello world");
        assert_eq!(commit_8.selection(), (3, 3));
        assert_eq!(commit_8.undo_len(), base_undo + 1);
        assert!(commit_8.undo());
        assert_eq!(commit_8.serialize_text(), "[Image #1]hello world");
        assert_eq!(commit_8.attachments().len(), 1);

        let mut commit_11 = ComposerInlineState::new();
        commit_11.drop_attachments_at(0, vec![img_att("A.png", 10, "image/png")], false);
        commit_11.apply_edit_range(10, 10, "hello world", (21, 21));
        commit_11.set_selection(5, 10);
        commit_11.apply_ime_edit_range(5, 10, "ㅎ", (5, 10), (8, 8), false, true);
        commit_11.apply_ime_edit_range(5, 8, "한", (8, 8), (11, 11), true, false);
        assert_eq!(commit_11.serialize_text(), "한hello world");
        assert_eq!(commit_11.selection(), (3, 3));

        let mut cancel = ComposerInlineState::new();
        cancel.drop_attachments_at(0, vec![img_att("A.png", 10, "image/png")], false);
        cancel.apply_edit_range(10, 10, "hello world", (21, 21));
        let cancel_base_undo = cancel.undo_len();
        cancel.set_selection(5, 10);
        cancel.apply_ime_edit_range(5, 10, "ㅎ", (5, 10), (8, 8), false, true);
        cancel.apply_ime_edit_range(5, 8, "", (8, 8), (8, 8), true, false);
        assert_eq!(cancel.serialize_text(), "hello world");
        assert_eq!(cancel.selection(), (0, 0));
        assert_eq!(cancel.undo_len(), cancel_base_undo + 1);
        assert!(cancel.undo());
        assert_eq!(cancel.serialize_text(), "[Image #1]hello world");
        assert_eq!(cancel.attachments().len(), 1);
    }

    #[test]
    fn duplicate_only_append_preserves_redo_stack() {
        let mut s = ComposerInlineState::new();
        s.append_attachments_preserve_chips(vec![img_att("A.png", 10, "image/png")], 0);
        s.apply_edit_range(10, 10, "hi", (12, 12));
        assert!(s.undo());
        assert!(s.can_redo());
        let rev_before = s.rev();
        let undo_before = s.undo_len();
        let inserted =
            s.append_attachments_preserve_chips(vec![img_att("A.png", 10, "image/png")], 10);
        assert!(inserted.is_empty());
        assert!(s.can_redo());
        assert_eq!(s.undo_len(), undo_before);
        assert_eq!(s.rev(), rev_before);
        assert!(s.redo());
        assert_eq!(s.serialize_text(), "[Image #1]hi");
    }

    #[test]
    fn r2_references_attachment_path_retains_undo_redo_and_ime_snapshots() {
        let dir = std::env::temp_dir().join(format!(
            "agentflow-composer-ux-r2-ref-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file_path = dir.join("clipboard-r2-ref.png");
        std::fs::write(&file_path, b"png").expect("temp file");
        let att = ComposerAttachment {
            path: file_path.clone(),
            name: "clipboard-r2-ref.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 3,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };

        let mut s = ComposerInlineState::new();
        let mut deferred = std::collections::HashSet::new();
        s.drop_attachments_at(0, vec![att], false);
        assert!(s.references_attachment_path(&file_path));

        let removed = s.remove_by_path(&file_path).expect("removed chip");
        crate::composer::release_or_defer_temp_path(
            &mut deferred,
            &removed.removed_path,
            |p| s.references_attachment_path(p),
            |p| {
                let _ = std::fs::remove_file(p);
            },
        );
        assert!(s.references_attachment_path(&file_path));
        assert!(deferred.contains(&file_path));
        assert!(file_path.exists());

        assert!(s.undo());
        assert_eq!(s.attachments().len(), 1);
        assert!(file_path.exists());

        assert!(s.redo());
        assert_eq!(s.attachments().len(), 0);
        assert!(s.references_attachment_path(&file_path));
        assert!(file_path.exists());

        s.clear();
        assert!(!s.references_attachment_path(&file_path));
        crate::composer::prune_deferred_temp_paths(
            &mut deferred,
            |p| s.references_attachment_path(p),
            |p| {
                let _ = std::fs::remove_file(p);
            },
        );
        assert!(!deferred.contains(&file_path));
        assert!(!file_path.exists());

        let ime_path = dir.join("clipboard-r2-ime.png");
        std::fs::write(&ime_path, b"png").expect("ime temp file");
        let ime_att = ComposerAttachment {
            path: ime_path.clone(),
            name: "clipboard-r2-ime.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 3,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };
        s.drop_attachments_at(0, vec![ime_att], false);
        let removed_ime = s.apply_ime_edit_range(0, 10, "ㅎ", (0, 10), (3, 3), false, true);
        assert_eq!(removed_ime, vec![ime_path.clone()]);
        assert!(s.is_ime_batch_active());
        assert!(s.references_attachment_path(&ime_path));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
