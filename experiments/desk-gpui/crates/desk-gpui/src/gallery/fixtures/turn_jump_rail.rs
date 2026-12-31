use crate::turn_bookmarks::{BookmarkScope, BookmarkTarget};
use gpui::{
    AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div,
    point, px, rgb, size,
};

use super::gallery_entries;
use super::sv;
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette, space, type_scale};
use crate::ui_components::turn_jump_rail::{
    TurnJumpRail, TurnRailEntry, render_turn_jump_rail, render_turn_jump_rail_header_bar,
};

const SOURCES: &[&str] = &["ui_components/turn_jump_rail.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(TurnJumpRail, SOURCES;
    "typical", Typical, typical, || sv(&["id:turn-jump-rail-list-trigger", "id:turn-jump-rail-root", "id:turn-jump-rail-strip"]), None;
);

struct TurnJumpRailPreview {
    rail: Entity<TurnJumpRail>,
    theme: ThemeMode,
}

impl Render for TurnJumpRailPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let vp = window.viewport_size();
        let usable = Bounds::new(
            point(px(0.0), px(0.0)),
            size(vp.width, (vp.height - px(space::S6U)).max(px(240.0))),
        );
        let header_bar = render_turn_jump_rail_header_bar(&self.rail, self.theme, usable, cx);
        let rail_el = render_turn_jump_rail(&self.rail, self.theme, usable, None, window, cx);
        let mut column = div()
            .w_full()
            .max_w(px(560.0))
            .flex()
            .flex_col()
            .gap(px(space::S2U));
        for i in 1..=8 {
            column = column.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .bg(rgb(palette.surface_card))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg))
                            .child(format!("{i}번째 요청")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(format!("변경 사항 {i}번을 검토했습니다.")),
                    ),
            );
        }
        div()
            .size_full()
            .overflow_hidden()
            .bg(rgb(palette.bg))
            .flex()
            .flex_col()
            .children(header_bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .pt(px(space::S4U))
                    .child(column)
                    .children(rail_el),
            )
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let rail = fx.app.new(|cx| {
        let mut rail = TurnJumpRail::new(cx);
        let entries = (1..=8)
            .map(|i| TurnRailEntry {
                id: format!("turn-{i}"),
                scope: BookmarkScope::Session {
                    session_id: "sess-demo".to_string(),
                    thread_id: "thread-demo".to_string(),
                },
                target: BookmarkTarget::Turn {
                    turn_id: format!("turn-{i}"),
                },
                anchor_item_id: format!("item-{i}"),
                visible_index: i - 1,
                title: format!("{i}번째 요청"),
                preview: format!("변경 사항 {i}번을 검토했습니다."),
                speaker_label: Some("Nara".to_string()),
                streaming: false,
                bookmarked: i == 3,
            })
            .collect();
        rail.sync_data_quiet(
            Some("sess-demo"),
            entries,
            false,
            Some("turn-8".to_string()),
        );
        rail
    });
    let preview = fx.app.new(|_| TurnJumpRailPreview { rail, theme });
    Box::new(move || preview.clone().into_any_element())
}
