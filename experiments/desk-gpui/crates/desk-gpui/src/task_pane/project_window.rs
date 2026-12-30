use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, Bounds, Div, IntoElement, ParentElement, Pixels, ScrollHandle, Styled, div, px,
};

use crate::theme::{sidebar_scroll, space};

pub(super) const MIN_PROJECTS: usize = 10;
const OVERSCAN: Pixels = px(sidebar_scroll::OFFSCREEN_BUILD_PX);
const TOLERANCE: Pixels = px(sidebar_scroll::SAVED_POSITION_TOLERANCE_PX);
const TASKS_BOTTOM_MARGIN: Pixels = px(space::S1U);

struct Geometry {
    key: u64,
    top: Pixels,
    height: Pixels,
    spans: Vec<Range<Pixels>>,
}

pub(super) struct Built {
    pub(super) indexes: Range<usize>,
    padding: Pixels,
    height: Pixels,
}

pub(super) struct Block {
    pub(super) row: AnyElement,
    pub(super) tasks: Option<Div>,
}

pub(super) fn rows(blocks: Vec<Block>) -> impl Iterator<Item = AnyElement> {
    blocks.into_iter().flat_map(|block| {
        let tasks = block
            .tasks
            .map(|tasks| tasks.mb(TASKS_BOTTOM_MARGIN).into_any_element());
        [Some(block.row), tasks].into_iter().flatten()
    })
}

#[derive(Clone, Default)]
pub(crate) struct ProjectWindow {
    saved: Rc<RefCell<Option<Geometry>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) built_probe: Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>>,
}

impl ProjectWindow {
    pub(super) fn near_view(
        &self,
        key: u64,
        scroll: &ScrollHandle,
        window_height: Pixels,
    ) -> Option<Built> {
        let saved = self.saved.borrow();
        let saved = saved.as_ref().filter(|saved| saved.key == key)?;
        let view = scroll.bounds().size.height;
        let max_offset = scroll.max_offset().height;
        let reach = window_height.max(view);
        let scrolled = (-scroll.offset().y).clamp(Pixels::ZERO, max_offset);
        let scrolled_after_growth = scrolled.min((view + max_offset - reach).max(Pixels::ZERO));
        let from = scrolled_after_growth - OVERSCAN - saved.top;
        let to = scrolled + reach + OVERSCAN - saved.top;
        let last = saved.spans.len().checked_sub(1)?;
        let start = saved
            .spans
            .partition_point(|span| span.end < from)
            .min(last);
        let end = saved.spans.partition_point(|span| span.start <= to);
        Some(Built {
            indexes: start..end.max(start + 1),
            padding: saved.spans[start].start,
            height: saved.height,
        })
    }

    pub(super) fn list(
        &self,
        built: Option<Built>,
        save_as: Option<u64>,
        scroll: &ScrollHandle,
        blocks: Vec<Block>,
    ) -> Div {
        let has_tasks: Vec<bool> = blocks.iter().map(|block| block.tasks.is_some()).collect();
        let this = self.clone();
        let scroll = scroll.clone();
        let list = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U));
        let list = match &built {
            Some(built) => list.h(built.height).pt(built.padding),
            None => list,
        };
        list.on_children_prepainted(move |children, window, _| {
            let mut children = children.into_iter();
            let blocks: Vec<Bounds<Pixels>> = has_tasks
                .iter()
                .filter_map(|has_tasks| {
                    let mut block = children.next()?;
                    if *has_tasks {
                        let tasks = children.next()?;
                        block.size.height = tasks.bottom() + TASKS_BOTTOM_MARGIN - block.top();
                    }
                    Some(block)
                })
                .collect();
            let first = built.as_ref().map_or(0, |built| built.indexes.start);
            #[cfg(any(test, feature = "test-support"))]
            this.built_probe
                .replace((first..).zip(blocks.iter().copied()).collect());
            let (Some(top), Some(bottom)) = (blocks.first(), blocks.last()) else {
                return;
            };
            let view = scroll.bounds();
            let content_top = view.top() + scroll.offset().y;
            let Some(built) = &built else {
                if let Some(key) = save_as {
                    this.saved.replace(Some(Geometry {
                        key,
                        top: top.top() - content_top,
                        height: bottom.bottom() - top.top(),
                        spans: blocks
                            .iter()
                            .map(|block| block.top() - top.top()..block.bottom() - top.top())
                            .collect(),
                    }));
                }
                return;
            };
            let list_top = top.top() - built.padding;
            let stale = this.saved.borrow().as_ref().is_none_or(|saved| {
                let moved = (list_top - content_top - saved.top).abs() > TOLERANCE;
                let resized = blocks
                    .iter()
                    .zip(&saved.spans[first..])
                    .any(|(block, span)| {
                        (block.size.height - (span.end - span.start)).abs() > TOLERANCE
                    });
                let gap_above = first > 0 && list_top + saved.spans[first - 1].end > view.top();
                let gap_below = saved
                    .spans
                    .get(built.indexes.end)
                    .is_some_and(|span| list_top + span.start < view.bottom());
                moved || resized || gap_above || gap_below
            });
            if stale {
                this.saved.take();
                window.request_animation_frame();
            }
        })
        .children(rows(blocks))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn forget(&self) {
        self.saved.take();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn stretch_saved(&self, ix: usize, by: Pixels) {
        if let Some(saved) = self.saved.borrow_mut().as_mut() {
            saved.height += by;
            saved.spans[ix].end += by;
            for span in &mut saved.spans[ix + 1..] {
                *span = span.start + by..span.end + by;
            }
        }
    }
}
