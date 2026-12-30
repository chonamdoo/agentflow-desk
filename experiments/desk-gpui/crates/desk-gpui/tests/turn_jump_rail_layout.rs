use gpui::{
    App, AppContext, Application, Bounds, Context, Entity, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, point, px, size,
};

use crate::theme::ThemeMode;
use crate::turn_bookmarks::{BookmarkScope, BookmarkTarget};
use crate::ui_components::turn_jump_rail::{
    TurnJumpRail, TurnRailEntry, compute_list_popover_max_height, render_turn_jump_rail_header_bar,
};

fn sample_entries(count: usize) -> Vec<TurnRailEntry> {
    (0..count)
        .map(|ix| TurnRailEntry {
            id: format!("t-{ix}"),
            scope: BookmarkScope::Session {
                session_id: "s1".to_string(),
                thread_id: "th1".to_string(),
            },
            target: BookmarkTarget::Turn {
                turn_id: format!("t-{ix}"),
            },
            anchor_item_id: format!("m-{ix}"),
            visible_index: ix,
            title: format!("질문 {ix}"),
            preview: format!("답변 {ix}"),
            speaker_label: None,
            streaming: false,
            bookmarked: ix == 1,
        })
        .collect()
}

struct ProbeView {
    rail: Entity<TurnJumpRail>,
}

impl Render for ProbeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let short_viewport = Bounds::new(point(px(0.0), px(40.0)), size(px(400.0), px(56.0)));
        let bar = render_turn_jump_rail_header_bar(&self.rail, ThemeMode::Dark, short_viewport, cx);
        div().size_full().flex().flex_col().children(bar)
    }
}

pub fn run() {
    Application::new()
        .with_assets(crate::icons::DeskAssets)
        .run(|cx: &mut App| {
            let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(400.0), px(380.0)));
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_window, cx| {
                    let rail = cx.new(TurnJumpRail::new);
                    rail.update(cx, |this, cx| {
                        this.sync_data_quiet(Some("s1"), sample_entries(3), false, None);
                        this.toggle_list_open(cx);
                        assert!(this.is_open(), "list should be open for 3 entries");
                        this.close_immediately(cx);
                        assert!(!this.is_open(), "close_immediately should close list");
                        assert!(
                            !this.handle_escape(cx),
                            "escape must not intercept after close"
                        );

                        this.toggle_list_open(cx);
                        assert!(this.is_open(), "list should reopen for 3 entries");
                        let closed_changed =
                            this.sync_data_quiet(Some("s1"), sample_entries(1), false, None);
                        assert!(closed_changed, "shrinking to 1 entry must report change");
                        assert!(!this.is_open(), "single entry must close open list");
                        assert!(
                            !this.handle_escape(cx),
                            "escape must not intercept with 1 entry"
                        );

                        this.sync_data_quiet(Some("s1"), sample_entries(4), false, None);
                        this.toggle_list_open(cx);
                        assert!(this.is_open(), "list should open at 400x380");
                        assert!(compute_list_popover_max_height(56.0) < 56.0);
                    });
                    cx.new(|_| ProbeView { rail })
                },
            );
            if let Err(err) = result {
                eprintln!("FAIL: failed to open 400x380 hidden window: {err}");
                std::process::exit(1);
            }
            cx.quit();
        });
}
