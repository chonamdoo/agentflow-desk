use std::path::PathBuf;

use gpui::{ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::first_run_af::{
    FirstRunAfCallbacks, FirstRunAfNotice, FirstRunAfState, render_first_run_af_banner,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["first_run_af.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(FirstRunAf, SOURCES;
    "typical", Typical, typical, || sv(&["id:first-run-af-banner"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut state = FirstRunAfState::from_startup(None, None);
        state.set_notice(Some(FirstRunAfNotice {
            state_root: Some(PathBuf::from("/Users/demo/.agent-flow")),
            path_export_line: Some("export PATH=\"$HOME/.agent-flow/bin:$PATH\"".to_string()),
            scope_init_missing: true,
            tools_resolve_error: Some("af binary not found".to_string()),
        }));
        let banner = render_first_run_af_banner(
            &state,
            false,
            NaraDisplayLang::Ko,
            palette,
            FirstRunAfCallbacks {
                on_copy_path: Box::new(|_, _| {}),
                on_dismiss_path: Box::new(|_| {}),
                on_copy_scope: Box::new(|_| {}),
                on_recheck_scope: Box::new(|_| {}),
                on_dismiss_error: Box::new(|_| {}),
            },
        );
        let content = div()
            .w_full()
            .max_w(px(720.0))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .children(banner);
        centered_scroll("gallery-first-run-af-scroll", &scroll, theme, content)
    })
}
