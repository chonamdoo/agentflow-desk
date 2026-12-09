use std::time::{Duration, Instant};

use gpui::{IntoElement, ParentElement, Styled, div, px};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::{ThemePalette, space};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind, build_thread_working_card_data};
use crate::working_card::{WorkingCardCallbacks, format_elapsed_ko, render_working_card};

const SOURCES: &[&str] = &["working_card.rs", "thread_pane.rs"];
const SESSION_ID: &str = "session-demo";
const ELAPSED_MS: u64 = 12_000;

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "done",
        class: StateClass::Typical,
        build: done,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_elapsed),
        min_nodes: Some(11),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "sending",
        class: StateClass::Busy,
        build: sending,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_elapsed),
        min_nodes: Some(12),
    },
];

fn expected_elapsed() -> Vec<String> {
    vec![format_elapsed_ko(ELAPSED_MS, false)]
}

fn item(id: &str, role_kind: ThreadRoleKind, body: &str) -> ThreadItemView {
    ThreadItemView {
        id: id.to_string(),
        badge: String::new(),
        role_kind,
        body: body.to_string(),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    }
}

fn done(fx: &mut FixtureCx) -> GalleryView {
    let items = [
        item(
            "item-user",
            ThreadRoleKind::User,
            "변경 사항을 확인해 주세요.",
        ),
        item("item-tool", ThreadRoleKind::Tool, "cargo test --locked"),
    ];
    card(fx, false, Some(ELAPSED_MS), &items)
}

fn sending(fx: &mut FixtureCx) -> GalleryView {
    card(fx, true, None, &[])
}

fn card(
    fx: &mut FixtureCx,
    sending: bool,
    final_elapsed_ms: Option<u64>,
    items: &[ThreadItemView],
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let started = Instant::now();
    let now = started + Duration::from_millis(ELAPSED_MS);
    let data = build_thread_working_card_data(
        SESSION_ID,
        "idle",
        sending,
        items,
        None,
        Some(started),
        Some(started),
        final_elapsed_ms,
        false,
        false,
        now,
    )
    .unwrap_or_else(|| panic!("the working card data builder returned no card"));
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(space::S6U))
            .child(render_working_card(
                &data,
                &WorkingCardCallbacks::default(),
                palette,
                false,
            ))
            .into_any_element()
    })
}
